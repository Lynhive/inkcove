use super::*;

struct Fixture {
    app: Option<App>,
    root: std::path::PathBuf,
    workspace_open: bool,
    _root_dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();

        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let settings = std::sync::Arc::new(mochi_core::settings::SettingsService::new(Some(
            root.join("settings.json"),
        )));
        let app = App::with_settings(settings).unwrap();
        Self {
            app: Some(app),
            root,
            workspace_open: false,
            _root_dir: root_dir,
        }
    }

    fn open_document(&mut self, name: &str, contents: &str) -> std::path::PathBuf {
        if !self.workspace_open {
            let root = self.root.clone();
            self.shell.open_workspace(&root, || {}).unwrap();
            self.workspace_open = true;
        }

        let path = self.root.join(name);
        std::fs::write(&path, contents).unwrap();
        assert!(self.shell.open_file(&path));
        self.state.view = crate::ui::chrome::WorkspaceView::Editor;
        self.sync_state();
        self.editor_engaged = true;
        self.focus = Focus::Main;
        self.sync_input_scopes();
        path
    }
}

impl std::ops::Deref for Fixture {
    type Target = App;

    fn deref(&self) -> &Self::Target {
        self.app.as_ref().expect("fixture App already dropped")
    }
}

impl std::ops::DerefMut for Fixture {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.app.as_mut().expect("fixture App already dropped")
    }
}

fn install_dialog(app: &mut App, text: &str) {
    app.overlays.dialog = Some(Dialog {
        title: "输入范围测试".into(),
        description: String::new(),
        field: Some(TextField::new("输入").with_text(text)),
        fields: Vec::new(),
        active_field: 0,
        error: String::new(),
        note: None,
        buttons: Vec::new(),
        dismiss: DialogAction::Dismiss,
        hover: None,
    });
    app.focus = Focus::Dialog;
    app.sync_input_scopes();
}

fn key(app: &mut App, key: u16, shift: bool, ctrl: bool) -> bool {
    app.on_key_down(HWND::default(), key, shift, ctrl, false)
}

#[test]
fn dialog_blocks_window_shortcuts_and_owns_typed_characters() {
    let mut fixture = Fixture::new();
    let path = fixture.open_document("guard.md", "磁盘正文");
    let tab_id = fixture.shell.active_tab_id().unwrap();
    fixture.shell.active_buffer_mut().unwrap().insert(" 未保存");
    let document_before = fixture
        .shell
        .active()
        .unwrap()
        .buffer()
        .unwrap()
        .text()
        .to_owned();
    let theme = mochi_core::app_settings::descriptor("appearance.themeMode").unwrap();
    let theme_before = fixture.app_settings.read(theme);
    let dark_before = fixture.state.dark;
    install_dialog(&mut fixture, "对话框");

    assert!(key(&mut fixture, b'S' as u16, false, true));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "磁盘正文");
    assert!(key(&mut fixture, b'W' as u16, false, true));
    assert_eq!(fixture.shell.active_tab_id(), Some(tab_id));
    assert!(key(&mut fixture, b'L' as u16, true, true));
    assert_eq!(fixture.app_settings.read(theme), theme_before);
    assert_eq!(fixture.state.dark, dark_before);

    assert!(key(&mut fixture, b'X' as u16, false, false));
    assert!(fixture.on_char('x'));
    assert_eq!(
        fixture
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .text(),
        "对话框x"
    );
    assert_eq!(
        fixture.shell.active().unwrap().buffer().unwrap().text(),
        document_before
    );
}

#[test]
fn date_time_picker_owns_digits_and_stale_characters_cannot_reach_the_document() {
    let mut fixture = Fixture::new();
    let mut document = mochi_core::base::create_base_document();
    document.tables[0].fields[0].field_type = mochi_core::base::FieldType::DateTime;
    document.tables[0]
        .records
        .push(mochi_core::base::BaseRecord {
            id: "record-1".into(),
            ..Default::default()
        });
    let raw = mochi_core::base::serialize_base_document(&document).unwrap();
    fixture.open_document("time.mcb", &raw);
    if let Some(viewer::Content::Base(state)) = fixture.viewer_content_mut() {
        state.editing = true;
    }
    fixture.on_base_click(crate::ui::base_view::Hit::Cell(0, 0));
    fixture.sync_input_scopes();

    assert_eq!(fixture.input_text_target(), TextTarget::BaseDateTime);
    let before = match fixture.viewer_tab() {
        Some((_, viewer::Content::Base(state))) => state.document.clone(),
        _ => panic!("base viewer missing"),
    };
    assert!(key(&mut fixture, u16::from(b'8'), false, false));
    assert!(fixture.on_char('8'));
    assert!(matches!(
        fixture.viewer_tab(),
        Some((_, viewer::Content::Base(state))) if state.date_time_input_active()
    ));
    fixture.on_ime_start();
    fixture.on_ime_composition("not a date", 10);
    fixture.on_ime_commit("not a date");
    assert!(matches!(
        fixture.viewer_tab(),
        Some((_, viewer::Content::Base(state))) if state.document == before
    ));

    assert!(key(&mut fixture, 0x1b, false, false));
    assert!(
        fixture.on_char('9'),
        "closing the popup must consume stale WM_CHAR"
    );
    assert!(matches!(
        fixture.viewer_tab(),
        Some((_, viewer::Content::Base(state)))
            if !state.date_time_input_active() && state.document == before
    ));
}

#[test]
fn escape_from_dialog_restores_settings_search_and_field_focus() {
    let mut fixture = Fixture::new();
    fixture.open_settings("general");

    fixture.prefs.search.set_text("外观");
    fixture.focus = Focus::SettingsSearch;
    fixture.sync_input_scopes();
    install_dialog(&mut fixture, "搜索前焦点");
    assert!(key(&mut fixture, 0x1b, false, false));
    assert!(fixture.overlays.dialog.is_none());
    assert!(fixture.overlays.settings_overlay.is_some());
    assert_eq!(fixture.focus, Focus::SettingsSearch);

    fixture.prefs.editing = Some(crate::ui::settings::EditingField {
        index: 0,
        field: TextField::new("设置值").with_text("原值"),
    });
    fixture.focus = Focus::SettingsField;
    fixture.sync_input_scopes();
    install_dialog(&mut fixture, "字段前焦点");
    assert!(key(&mut fixture, 0x1b, false, false));
    assert!(fixture.overlays.dialog.is_none());
    assert_eq!(fixture.focus, Focus::SettingsField);
}

#[test]
fn separate_app_instances_keep_their_input_scopes_independent() {
    let mut first = Fixture::new();
    let mut second = Fixture::new();
    first.open_document("first.md", "first");
    second.open_document("second.md", "second");
    let first_tab = first.shell.active_tab_id().unwrap();
    let second_tab = second.shell.active_tab_id().unwrap();
    install_dialog(&mut first, "");

    assert!(key(&mut first, b'W' as u16, false, true));
    assert!(first.overlays.dialog.is_some());
    assert_eq!(first.shell.active_tab_id(), Some(first_tab));

    assert!(key(&mut second, b'W' as u16, false, true));
    assert!(second.overlays.dialog.is_none());
    assert_ne!(second.shell.active_tab_id(), Some(second_tab));
    assert!(first.overlays.dialog.is_some());
    assert_eq!(first.shell.active_tab_id(), Some(first_tab));
}

#[test]
fn dialog_receives_characters_instead_of_a_menu_behind_it() {
    let mut fixture = Fixture::new();
    let mut menu = Menu::<MenuAction>::open_at(
        Vec::new(),
        20.0,
        20.0,
        Rect::from_size(0.0, 0.0, 640.0, 480.0),
    );
    menu.search = Some(TextField::new("菜单搜索").with_text("menu"));
    fixture.overlays.menu = Some(menu);
    install_dialog(&mut fixture, "dialog");

    assert!(fixture.on_char('!'));
    assert_eq!(
        fixture
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .text(),
        "menu"
    );
    assert_eq!(
        fixture
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .text(),
        "dialog!"
    );
}

#[test]
fn character_queued_for_dialog_does_not_fall_through_after_escape() {
    let mut fixture = Fixture::new();
    fixture.open_settings("general");
    fixture.prefs.search.set_text("先前查询");
    fixture.focus = Focus::SettingsSearch;
    fixture.sync_input_scopes();
    install_dialog(&mut fixture, "");

    assert!(key(&mut fixture, 0x1b, false, false));
    assert!(fixture.overlays.dialog.is_none());
    assert_eq!(fixture.focus, Focus::SettingsSearch);
    // Models a WM_CHAR translated from the keydown that just dismissed the dialog.
    assert!(fixture.on_char('x'));
    assert_eq!(fixture.prefs.search.text(), "先前查询");
}

#[test]
fn ime_started_in_dialog_is_discarded_if_dialog_closes_before_commit() {
    let mut fixture = Fixture::new();
    let path = fixture.open_document("ime.md", "正文");
    install_dialog(&mut fixture, "");

    fixture.on_ime_start();
    fixture.on_ime_composition("拼", 3);
    assert_eq!(
        fixture
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .buffer
            .composition()
            .map(|composition| composition.text.as_str()),
        Some("拼")
    );

    assert!(key(&mut fixture, 0x1b, false, false));
    assert!(fixture.overlays.dialog.is_none());
    fixture.on_ime_commit("拼音");
    assert_eq!(
        fixture.shell.active().unwrap().buffer().unwrap().text(),
        "正文"
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "正文");
}

#[test]
fn replacing_dialog_invalidates_old_ime_commit_even_for_same_scope_kind() {
    let mut fixture = Fixture::new();
    install_dialog(&mut fixture, "旧字段");
    fixture.on_ime_start();
    fixture.on_ime_composition("旧", 3);

    // Same title and scope kind, but a fresh text buffer means a new activation.
    fixture.overlays.dialog = Some(Dialog {
        title: "输入范围测试".into(),
        description: String::new(),
        field: Some(TextField::new("输入").with_text("新字段")),
        fields: Vec::new(),
        active_field: 0,
        error: String::new(),
        note: None,
        buttons: Vec::new(),
        dismiss: DialogAction::Dismiss,
        hover: None,
    });
    fixture.sync_input_scopes();
    fixture.on_ime_commit("旧输入法提交");

    let field = fixture
        .overlays
        .dialog
        .as_ref()
        .unwrap()
        .field
        .as_ref()
        .unwrap();
    assert_eq!(field.text(), "新字段");
    assert!(field.buffer.composition().is_none());
}

#[test]
fn source_ctrl_tab_switches_tabs_without_inserting_indentation() {
    let mut fixture = Fixture::new();
    fixture.open_document("first.md", "first");
    let first_tab = fixture.shell.active_tab_id().unwrap();

    let second_path = fixture.root.join("second.md");
    std::fs::write(&second_path, "second source").unwrap();
    assert!(fixture.shell.open_file(&second_path));
    fixture.state.view = crate::ui::chrome::WorkspaceView::Editor;
    fixture.sync_state();
    fixture.editor_engaged = true;
    fixture.focus = Focus::Main;
    fixture.sync_input_scopes();
    let second_tab = fixture.shell.active_tab_id().unwrap();
    let second_text = fixture
        .shell
        .active()
        .unwrap()
        .buffer()
        .unwrap()
        .text()
        .to_owned();
    fixture.toggle_source_mode();
    assert!(fixture.shell.active().unwrap().source_mode());
    fixture
        .shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(0, false);

    assert!(key(&mut fixture, 0x09, false, true));
    assert_eq!(fixture.shell.active_tab_id(), Some(first_tab));
    let second_index = fixture.shell.tab_index_by_id(second_tab).unwrap();
    assert_eq!(
        fixture.shell.tabs()[second_index].buffer().unwrap().text(),
        second_text
    );
}

#[test]
fn nonmodal_search_field_ctrl_s_bubbles_to_the_window_save_binding() {
    let mut fixture = Fixture::new();
    let path = fixture.open_document("field-save.md", "disk");
    fixture
        .shell
        .active_buffer_mut()
        .unwrap()
        .insert(" changed");
    let expected = fixture
        .shell
        .active()
        .unwrap()
        .buffer()
        .unwrap()
        .text()
        .to_owned();
    fixture.side.search.set_text("query");
    fixture.focus = Focus::SidebarSearch;
    fixture.sync_input_scopes();

    assert!(key(&mut fixture, b'S' as u16, false, true));
    assert_eq!(std::fs::read_to_string(path).unwrap(), expected);
    assert!(!fixture.shell.active().unwrap().buffer().unwrap().dirty());
    assert_eq!(fixture.side.search.text(), "query");
}

#[test]
fn field_ctrl_z_undoes_the_field_without_undoing_the_document() {
    let mut fixture = Fixture::new();
    fixture.open_document("field-undo.md", "正文");
    fixture.side.search.set_text("ab");
    fixture.focus = Focus::SidebarSearch;
    fixture.sync_input_scopes();

    assert!(fixture.on_char('c'));
    assert_eq!(fixture.side.search.text(), "abc");
    assert!(key(&mut fixture, b'Z' as u16, false, true));
    assert_eq!(fixture.side.search.text(), "ab");
    assert_eq!(
        fixture.shell.active().unwrap().buffer().unwrap().text(),
        "正文"
    );
}

#[test]
fn closing_settings_does_not_restore_focus_to_a_hidden_sidebar_search() {
    use mochi_core::app_settings::{self, SettingValue};

    let mut fixture = Fixture::new();
    fixture.open_document("hidden-sidebar-search.md", "正文");

    fixture.side.search.set_text("tree query");
    fixture.focus = Focus::SidebarSearch;
    fixture.sync_input_scopes();
    fixture.on_ime_start();
    fixture.on_ime_composition("拼", 3);
    assert!(fixture.side.search.buffer.composition().is_some());

    // Let Settings capture the actual tree-search parent focus before moving
    // focus into its own search control.
    fixture.open_settings("customization");
    fixture.sync_input_scopes();
    fixture.focus = Focus::SettingsSearch;
    fixture.sync_input_scopes();
    let tree_search = app_settings::descriptor("sidebar.top.treeSearch").unwrap();
    fixture
        .app_settings
        .write(tree_search, &SettingValue::Bool(false));
    fixture.apply_setting_side_effects(&tree_search.key);
    fixture.close_settings();

    assert_eq!(fixture.focus, Focus::Main);
    assert!(fixture.side.search.buffer.composition().is_none());
    let tree_query = fixture.side.search.text().to_owned();
    fixture.on_char('x');
    assert_eq!(fixture.side.search.text(), tree_query);

    fixture.state.view = crate::ui::chrome::WorkspaceView::MochiAi;
    fixture.ai.workspace.query.set_text("AI query");
    fixture.focus = Focus::AiSessionQuery;
    fixture.sync_input_scopes();
    fixture.on_ime_start();
    fixture.on_ime_composition("拼", 3);
    assert!(fixture.ai.workspace.query.buffer.composition().is_some());

    fixture.open_settings("customization");
    fixture.sync_input_scopes();
    fixture.focus = Focus::SettingsSearch;
    fixture.sync_input_scopes();
    let ai_search = app_settings::descriptor("sidebar.top.aiSearch").unwrap();
    fixture
        .app_settings
        .write(ai_search, &SettingValue::Bool(false));
    fixture.apply_setting_side_effects(&ai_search.key);
    fixture.close_settings();

    assert_eq!(fixture.focus, Focus::Main);
    assert!(fixture.ai.workspace.query.buffer.composition().is_none());
    let ai_query = fixture.ai.workspace.query.text().to_owned();
    fixture.on_char('y');
    assert_eq!(fixture.ai.workspace.query.text(), ai_query);
}

#[test]
fn template_picker_receives_tab_and_enter_and_blocks_its_queued_space() {
    let mut fixture = Fixture::new();
    fixture.open_document("template-parent.md", "正文");
    fixture.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
    fixture.overlays.template_picker = Some(crate::ui::template_picker::Picker::new(
        fixture.root.clone(),
        vec![],
    ));
    fixture.focus = Focus::Dialog;
    assert!(key(&mut fixture, 9, false, false));
    assert_eq!(
        fixture.overlays.template_picker.as_ref().unwrap().focused,
        Some(crate::ui::template_picker::Hit::Blank)
    );
    assert!(key(&mut fixture, 9, false, false));
    assert_eq!(
        fixture.overlays.template_picker.as_ref().unwrap().focused,
        Some(crate::ui::template_picker::Hit::Cancel)
    );
    assert!(key(&mut fixture, 13, false, false));
    assert!(fixture.overlays.template_picker.is_none());
    assert!(fixture.on_char(' '));
    assert_eq!(
        fixture.shell.active().unwrap().buffer().unwrap().text(),
        "正文"
    );
}

#[test]
fn ime_and_surrogate_messages_do_not_cross_fields_inside_one_modal() {
    let mut fixture = Fixture::new();
    let root = fixture.root.clone();
    fixture.open_link_dialog(root);
    fixture.on_ime_start();
    fixture.on_ime_composition("旧组合", 3);
    assert!(key(&mut fixture, 9, false, false));
    fixture.on_ime_commit("不得进URL");
    let dialog = fixture.overlays.dialog.as_ref().unwrap();
    assert!(dialog.field_at(0).unwrap().buffer.composition().is_none());
    assert!(dialog.field_text(1).is_empty());
    fixture.on_ime_cancel();
    fixture.on_utf16_char(0xd83d);
    fixture.overlays.dialog.as_mut().unwrap().focus_field(0);
    assert!(!fixture.on_utf16_char(0xde00));
    assert!(fixture
        .overlays
        .dialog
        .as_ref()
        .unwrap()
        .field_text(0)
        .is_empty());
}

#[test]
fn custom_window_binding_and_suppressed_old_binding_skip_editor_indentation() {
    struct ResetBindings;
    impl Drop for ResetBindings {
        fn drop(&mut self) {
            crate::ui::shortcuts::load(None);
        }
    }
    let _reset = ResetBindings;
    let mut fixture = Fixture::new();
    fixture.open_document("remap.md", "正文");
    let raw = crate::ui::shortcuts::prepare("Ctrl+Tab", "Alt+Q").unwrap();
    crate::ui::shortcuts::load(Some(&raw));
    assert!(key(&mut fixture, 9, false, true));
    assert_eq!(
        fixture.shell.active().unwrap().buffer().unwrap().text(),
        "正文"
    );
    let path = fixture.root.join("second-remap.md");
    std::fs::write(&path, "second").unwrap();
    assert!(fixture.shell.open_file(&path));
    assert!(fixture.on_key_down(HWND::default(), b'Q' as u16, false, false, true));
    assert_eq!(
        fixture.shell.active().unwrap().buffer().unwrap().text(),
        "正文"
    );
}

#[test]
fn replacing_a_settings_field_rejects_old_ime_without_canceling_new_composition() {
    let mut fixture = Fixture::new();
    fixture.open_settings("general");
    fixture.prefs.editing = Some(crate::ui::settings::EditingField {
        index: 0,
        field: TextField::new("first"),
    });
    fixture.focus = Focus::SettingsField;
    fixture.on_ime_start();
    fixture.on_ime_composition("old", 3);
    let mut next = TextField::new("second").with_text("new value");
    next.buffer.set_composition("new composition", 3);
    fixture.prefs.editing = Some(crate::ui::settings::EditingField {
        index: 1,
        field: next,
    });
    fixture.on_ime_commit("stale commit");
    let field = &fixture.prefs.editing.as_ref().unwrap().field;
    assert_eq!(field.text(), "new value");
    assert_eq!(field.buffer.composition().unwrap().text, "new composition");
}
