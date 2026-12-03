use serde_json::json;

use super::compatibility::{paint_banner, paint_details};
use super::*;
use crate::ui::draw::DrawCmd;

fn read_only_state() -> State {
    State {
        data: Some(AgendaData::default()),
        compatibility: core::AgendaCompatibilityReport {
            reasons: vec!["tasks[0].status contains future-status".into()],
        },
        unsupported_records: vec![core::UnsupportedAgendaRecord {
            kind: Kind::Task,
            id: "task-future".into(),
            title: "Original future task".into(),
            raw: json!({
                "id": "task-future",
                "title": "Original future task",
                "status": "future-status",
                "priority": "future-priority",
                "future_payload": {"preserve": "original-value"}
            }),
            reason: "The original status is not supported by this version".into(),
        }],
        ..State::default()
    }
}

fn labels(list: &DrawList) -> Vec<&str> {
    list.cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn render_details(state: &State, area: Rect) -> (DrawList, Layout) {
    let mut list = DrawList::default();
    let mut layout = Layout::default();
    paint_details(
        &mut list,
        &mut layout,
        area,
        state,
        &theme::configured_palette(false),
    );
    assert!(list.finish().is_ok());
    (list, layout)
}

#[test]
fn compatible_state_has_no_protection_banner_or_new_hits() {
    let area = Rect::new(30.0, 50.0, 900.0, 600.0);
    let mut list = DrawList::default();
    let mut layout = Layout::default();
    let remaining = paint_banner(
        &mut list,
        &mut layout,
        area,
        &State::default(),
        &theme::configured_palette(false),
    );
    assert_eq!(remaining, area);
    assert!(list.cmds().is_empty());
    assert!(layout.entries.is_empty());
}

#[test]
fn protection_banner_reflows_inside_narrow_areas_and_stays_above_scrolling() {
    let palette = theme::configured_palette(false);
    for width in [160.0, 320.0, 900.0] {
        let area = Rect::new(30.0, 50.0, 30.0 + width, 650.0);
        let mut state = read_only_state();
        let mut first_list = DrawList::default();
        let mut first_layout = Layout::default();
        let remaining = paint_banner(&mut first_list, &mut first_layout, area, &state, &palette);
        assert!(first_list.finish().is_ok());
        assert_eq!(remaining.left, area.left);
        assert_eq!(remaining.right, area.right);
        assert!(remaining.top > area.top && remaining.top < area.bottom);
        assert!(first_layout
            .entries
            .iter()
            .any(|(_, hit)| *hit == Hit::CompatibilityDetails));
        for (rect, hit) in &first_layout.entries {
            assert_eq!(*hit, Hit::CompatibilityDetails);
            assert_eq!(rect.intersect(&area), *rect);
        }
        for cmd in first_list.cmds() {
            if let DrawCmd::Text { rect, .. } = cmd {
                assert!(rect.left >= area.left && rect.right <= area.right);
                assert!(!rect.is_empty());
            }
        }
        state.scroll = 4000.0;
        let mut scrolled_list = DrawList::default();
        let mut scrolled_layout = Layout::default();
        assert_eq!(
            paint_banner(
                &mut scrolled_list,
                &mut scrolled_layout,
                area,
                &state,
                &palette,
            ),
            remaining
        );
        assert_eq!(first_list.cmds(), scrolled_list.cmds());
        assert_eq!(first_layout.entries, scrolled_layout.entries);
    }
}

#[test]
fn details_show_original_unknown_states_and_payload_without_todo_fallback() {
    let state = read_only_state();
    let (list, layout) = render_details(&state, Rect::new(0.0, 0.0, 1100.0, 1600.0));
    let text = labels(&list).join("\n");
    assert!(text.contains("Original future task"));
    assert!(text.contains("task-future"));
    assert!(text.contains("future-status"));
    assert!(text.contains("future-priority"));
    assert!(text.contains("future_payload"));
    assert!(text.contains("original-value"));
    assert!(!labels(&list).contains(&TaskStatus::Todo.label()));
    assert!(layout
        .entries
        .iter()
        .all(|(_, hit)| *hit == Hit::CompatibilityClose));
    assert!(layout.rect_of(&Hit::CompatibilityClose).is_some());
    assert!(layout.content_height > 0.0);
}

#[test]
fn every_reason_is_available_even_when_no_record_has_an_unknown_enum() {
    let mut state = read_only_state();
    state.unsupported_records.clear();
    state.compatibility.reasons = vec![
        "settings.future_field must be preserved".into(),
        "tasks[0].steps[0].future_field must be preserved".into(),
        "occurrence_backlog[0].future_field must be preserved".into(),
    ];
    let (list, _) = render_details(&state, Rect::new(0.0, 0.0, 1200.0, 1000.0));
    let text = labels(&list).join("\n");
    for reason in &state.compatibility.reasons {
        assert!(text.contains(reason));
    }
    assert!(text.contains(tr("ui.agenda.compatibility.empty")));
}

#[test]
fn full_document_preserves_unknown_field_values_outside_supported_records() {
    let mut state = read_only_state();
    state.unsupported_records.clear();
    state.compatibility_raw_document = Some(json!({
        "version": 99,
        "future_collection": [{"future_field": "whole-document-marker"}],
        "settings": {"future_theme": "original-theme"}
    }));
    let (list, _) = render_details(&state, Rect::new(0.0, 0.0, 1200.0, 1800.0));
    let text = labels(&list).join("\n");
    assert!(text.contains(tr("ui.agenda.compatibility.raw_document")));
    assert!(text.contains("whole-document-marker"));
    assert!(text.contains("original-theme"));
    state.compatibility_record = Some(("Selected task".into(), json!({"id": "task-selected"})));
    let (selected, _) = render_details(&state, Rect::new(0.0, 0.0, 1200.0, 1800.0));
    assert!(!labels(&selected)
        .join("\n")
        .contains("whole-document-marker"));
}

#[test]
fn selected_known_raw_record_wraps_and_can_be_scrolled_to_its_end() {
    let mut state = read_only_state();
    state.compatibility_record = Some((
        "Selected supported task".into(),
        json!({
            "id": "task-selected",
            "status": "done",
            "future_notes": vec!["Long original text with 中文内容 that must remain readable"; 40],
            "z_tail": "raw-tail-marker"
        }),
    ));
    let area = Rect::new(30.0, 60.0, 250.0, 420.0);
    let (first, first_layout) = render_details(&state, area);
    assert!(first_layout.max_scroll() > 0.0);
    assert!(!labels(&first).join("").contains("raw-tail-marker"));
    assert!(labels(&first).join("").contains("Selected supported task"));
    state.scroll = first_layout.max_scroll();
    let (last, last_layout) = render_details(&state, area);
    assert!(labels(&last).join("").contains("raw-tail-marker"));
    assert!((last_layout.content_height - first_layout.content_height).abs() < 0.1);
    assert_eq!(last_layout.viewport, first_layout.viewport);
    assert_eq!(
        last_layout.rect_of(&Hit::CompatibilityClose),
        first_layout.rect_of(&Hit::CompatibilityClose)
    );
    for (rect, hit) in &last_layout.entries {
        assert_eq!(*hit, Hit::CompatibilityClose);
        assert_eq!(rect.intersect(&area), *rect);
    }
    for cmd in last.cmds() {
        if let DrawCmd::Text { rect, .. } = cmd {
            assert!(rect.left >= area.left && rect.right <= area.right);
            assert!(!rect.intersect(&area).is_empty());
        }
    }
}

#[test]
fn empty_viewport_has_no_hits_or_unbalanced_clips() {
    let (list, layout) = render_details(&read_only_state(), Rect::ZERO);
    assert!(list.cmds().is_empty());
    assert!(layout.entries.is_empty());
    assert_eq!(layout.content_height, 0.0);
}

fn supported_records() -> AgendaData {
    serde_json::from_value(json!({
        "version": core::DATA_VERSION,
        "wishes": [{"id": "wish-known", "title": "Known wish"}],
        "goals": [{"id": "goal-known", "title": "Known goal"}],
        "tasks": [
            {"id": "task-known", "title": "Known task", "due": "2026-10-17"},
            {"id": "task-deleted", "title": "Known deleted task", "deleted_at": "2026-10-16T12:00:00Z"}
        ],
        "entries": [{
            "id": "ent-known", "title": "Known entry",
            "start": "2026-10-17T09:00", "end": "2026-10-17T10:00"
        }],
        "routines": [{
            "id": "rtn-known", "title": "Known routine", "rule": "FREQ=DAILY",
            "start_date": "2026-10-17", "duration_minutes": 30
        }],
        "projects": [{"id": "proj-known", "name": "Known project"}]
    }))
    .unwrap()
}

fn state_with_dirty_panel() -> State {
    let mut state = read_only_state();
    let data = supported_records();
    let mut panel = panel::Panel::open(&data, "task-known").unwrap();
    panel
        .field_mut(panel::Field::Title)
        .unwrap()
        .set_text("Unsaved panel title");
    assert!(panel.dirty());
    state.now = at::parse_stamp("2026-10-17T12:00").unwrap();
    state.date = state.now.date();
    state.month = state.date;
    state.panel = Some(panel);
    state.panel_docked = false;
    state.write_mode = true;
    state.data = Some(data);
    state
}

#[test]
fn every_main_view_limits_read_only_hits_and_preserves_a_dirty_hidden_panel() {
    let palette = theme::configured_palette(false);
    for view in View::ALL {
        for width in [320.0, 1200.0] {
            let area = Rect::new(40.0, 50.0, 40.0 + width, 900.0);
            let mut state = state_with_dirty_panel();
            state.view = view;
            let before = state.data.clone();
            let mut list = DrawList::default();
            let layout = super::paint(&mut list, area, &mut state, None, &palette);
            assert!(list.finish().is_ok(), "{view:?} at {width}");
            assert!(layout.read_only);
            assert!(layout
                .entries
                .iter()
                .all(|(_, hit)| hit.allowed_when_read_only()));
            assert!(layout.fields.is_empty());
            assert!(layout.panel_rect.is_empty());
            assert!(layout.quick.is_empty());
            assert!(layout.rect_of(&Hit::CompatibilityDetails).is_some());
            assert!(layout.rect_of(&Hit::Query).is_some());
            for (rect, hit) in &layout.entries {
                if matches!(
                    hit,
                    Hit::Query | Hit::Prev | Hit::Next | Hit::Today | Hit::CompatibilityDetails
                ) {
                    assert_eq!(rect.intersect(&area), *rect, "{view:?} {hit:?} at {width}");
                }
            }
            assert_eq!(state.data, before);
            let panel = state.panel.as_ref().unwrap();
            assert!(panel.dirty());
            assert_eq!(
                panel.field(panel::Field::Title).unwrap().text(),
                "Unsaved panel title"
            );
        }
    }
}

#[test]
fn a_compatible_replacement_restores_normal_controls_and_the_existing_panel() {
    let mut state = state_with_dirty_panel();
    state.view = View::Todos;
    let area = Rect::new(0.0, 0.0, 1200.0, 1000.0);
    let palette = theme::configured_palette(false);
    let mut protected = DrawList::default();
    let protected_layout = super::paint(&mut protected, area, &mut state, None, &palette);
    assert!(protected_layout.read_only);
    state.compatibility = core::AgendaCompatibilityReport::default();
    state.unsupported_records.clear();
    state.compatibility_raw_document = None;
    state.compatibility_details = false;
    state.compatibility_record = None;
    let mut writable = DrawList::default();
    let layout = super::paint(&mut writable, area, &mut state, None, &palette);
    assert!(writable.finish().is_ok());
    assert!(!layout.read_only);
    assert!(layout.rect_of(&Hit::CompatibilityDetails).is_none());
    assert!(layout.rect_of(&Hit::QuickInput).is_some());
    assert!(layout.rect_of(&Hit::ToggleWriteMode).is_some());
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| matches!(hit, Hit::Panel(_))));
    assert!(!layout.fields.is_empty());
    assert!(!layout.panel_rect.is_empty());
    let panel = state.panel.as_ref().unwrap();
    assert!(panel.dirty());
    assert_eq!(
        panel.field(panel::Field::Title).unwrap().text(),
        "Unsaved panel title"
    );
}
