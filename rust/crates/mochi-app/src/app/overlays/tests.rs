use super::*;
use crate::ui::draw::DrawCmd;
use crate::ui::widgets::DialogNote;

fn with_app(test: impl FnOnce(&mut App)) {
    let _com = mochi_platform::com::ComGuard::sta().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.path().join("settings.json"),
    ))))
    .unwrap();
    app.renderer.prepare_snapshot(1000, 720, 96.0).unwrap();
    test(&mut app);
}

fn dialog() -> Dialog<DialogAction> {
    Dialog {
        title: "Overlay dialog".into(),
        description: String::new(),
        field: Some(TextField::new("").with_text("unchanged")),
        fields: Vec::new(),
        active_field: 0,
        error: String::new(),
        note: None,
        buttons: Vec::new(),
        dismiss: DialogAction::Dismiss,
        hover: None,
    }
}

#[test]
fn dialog_drawn_above_preview_also_receives_the_backdrop_click() {
    with_app(|app| {
        app.overlays.image_preview = Some("overlay-test.png".into());
        app.overlays.dialog = Some(dialog());
        app.focus = Focus::Dialog;
        app.sync_input_scopes();
        app.paint_overlay_range(
            Layer::ImagePreview,
            Layer::Dialog,
            &theme::configured_palette(false),
        );
        let commands = app.list.cmds();
        let image = commands
            .iter()
            .position(|cmd| matches!(cmd, DrawCmd::Image { src, .. } if src == "overlay-test.png"))
            .unwrap();
        let title = commands
            .iter()
            .position(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "Overlay dialog"))
            .unwrap();
        assert!(image < title);
        assert_eq!(app.top_overlay_layer(), Some(Layer::Dialog));
        assert_eq!(app.input_text_target(), TextTarget::Dialog);

        app.on_click(0.0, 0.0);
        assert!(app.overlays.dialog.is_none());
        assert!(app.overlays.image_preview.is_some());
        assert_eq!(app.top_overlay_layer(), Some(Layer::ImagePreview));
        assert_eq!(app.input_text_target(), TextTarget::Blocked);
    });
}

#[test]
fn export_above_dialog_owns_hover_cursor_and_click() {
    use windows::Win32::UI::WindowsAndMessaging::IDC_HAND;
    with_app(|app| {
        app.overlays.dialog = Some(dialog());
        app.overlays.export_form = Some(crate::ui::export_dialog::State::new(
            PathBuf::from("note.md"),
            "pdf".into(),
        ));
        let viewport = app.renderer.viewport();
        let panel = app.overlays.export_form.as_ref().unwrap().rect(viewport);
        let (x, y) = (panel.right - 28.0, panel.top + 28.0);
        assert!(app.on_mouse_move(x, y));
        assert_eq!(
            app.overlays.export_form.as_ref().unwrap().hover,
            Some(crate::ui::export_dialog::CLOSE_HIT)
        );
        assert_eq!(app.overlays.dialog.as_ref().unwrap().hover, None);
        assert_eq!(app.cursor_for(x, y), Some(IDC_HAND));
        assert_eq!(
            app.control_feedback_rect(x, y),
            app.overlays
                .export_form
                .as_ref()
                .unwrap()
                .feedback_rect(viewport, x, y)
        );
        app.on_click(x, y);
        assert!(app.overlays.export_form.is_none());
        assert!(app.overlays.dialog.is_some());
    });
}

#[test]
fn wheel_cannot_scroll_markdown_dialog_beneath_export() {
    with_app(|app| {
        let mut state = dialog();
        state.note = Some(DialogNote::Markdown {
            source: (0..120).map(|line| format!("Line {line}\n\n")).collect(),
            scroll: 0.0,
        });
        let bar = state.note_scrollbar_bar(app.renderer.viewport()).unwrap();
        let (x, y) = (bar.hotzone.left - 8.0, bar.track.top + 12.0);
        app.overlays.dialog = Some(state);
        app.overlays.export_form = Some(crate::ui::export_dialog::State::new(
            PathBuf::from("note.md"),
            "pdf".into(),
        ));
        app.on_wheel(x, y, -120);
        assert!(matches!(
            app.overlays.dialog.as_ref().unwrap().note,
            Some(DialogNote::Markdown { scroll: 0.0, .. })
        ));
        app.overlays.export_form = None;
        app.on_wheel(x, y, -120);
        assert!(
            matches!(app.overlays.dialog.as_ref().unwrap().note, Some(DialogNote::Markdown { scroll, .. }) if scroll > 0.0)
        );
    });
}

#[test]
fn higher_modal_query_uses_layer_order_even_when_reference_layer_is_closed() {
    with_app(|app| {
        app.overlays.image_preview = Some("overlay-test.png".into());
        assert!(app.has_modal_above(ScopeKind::Menu));
        assert!(!app.has_modal_above(ScopeKind::Dialog));
        app.overlays.dialog = Some(dialog());
        assert!(app.has_modal_above(ScopeKind::Search));
        app.overlays.dialog = None;
        assert!(!app.has_modal_above(ScopeKind::Search));
    });
}

#[test]
fn search_drawn_above_preview_keeps_its_control_feedback() {
    with_app(|app| {
        app.overlays.image_preview = Some("overlay-test.png".into());
        app.overlays.search = Some(SearchState::default());
        app.paint_overlay_range(
            Layer::ImagePreview,
            Layer::Search,
            &theme::configured_palette(false),
        );
        let rect = app
            .overlays
            .search_layout
            .rect_of(SearchHit::CaseSensitive)
            .unwrap();
        let (x, y) = (
            (rect.left + rect.right) * 0.5,
            (rect.top + rect.bottom) * 0.5,
        );
        assert_eq!(app.top_overlay_layer(), Some(Layer::Search));
        assert_eq!(app.control_feedback_rect(x, y), Some(rect));
        assert!(app.overlay_pointer_move(x, y).is_some());
        assert!(app.overlays.image_preview.is_some());
    });
}
