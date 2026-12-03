use super::*;

#[test]
fn folder_prompt_dialog_saves_its_target_and_cancel_keeps_saved_content() {
    let fixture = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(fixture.service()).unwrap();
    let root = app.settings.file_path().parent().unwrap().to_path_buf();
    app.shell.open_workspace(&root, || {}).unwrap();
    app.ai_new_session();
    let session_id = app.ai.panel.active.as_ref().unwrap().id.clone();
    let service = app.ai_session_service().unwrap();
    let mut index = service.load_index();
    index.projects = vec![
        ai_session::AiProject {
            id: "first".into(),
            name: "第一个文件夹".into(),
            system_prompt: "旧提示词".into(),
            ..Default::default()
        },
        ai_session::AiProject {
            id: "second".into(),
            name: "第二个文件夹".into(),
            system_prompt: "另一个提示词".into(),
            ..Default::default()
        },
    ];
    index.sessions[0].project_id = Some("first".into());
    service.save_index(&index).unwrap();
    app.ai_apply_session_index(index);

    app.ai_project_menu(Some("first"), 20.0, 20.0);
    let actions = app
        .overlays
        .menu
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|item| item.action.clone())
        .collect::<Vec<_>>();
    assert!(actions.contains(&MenuAction::AiPrompt(None)));
    assert!(actions.contains(&MenuAction::AiPrompt(Some("first".into()))));

    app.ai_edit_prompt(Some("first"));
    let dialog = app.overlays.dialog.as_ref().unwrap();
    assert!(dialog.is_multiline_editor());
    assert!(dialog.description.is_empty());
    assert_eq!(dialog.field.as_ref().unwrap().text(), "旧提示词");
    app.overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .set_text("未保存");
    assert!(app.on_edit_key(0x1b, false, false));
    assert_eq!(service.load_index().projects[0].system_prompt, "旧提示词");

    app.ai_edit_prompt(Some("first"));
    app.overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .set_text("第一行\n第二行");
    // Reassignment after opening the dialog must not change which folder it edits.
    let mut updated = service.load_index();
    updated.sessions[0].project_id = Some("second".into());
    service.save_index(&updated).unwrap();
    app.ai_apply_session_index(updated);
    assert!(app.on_edit_key(0x0d, false, true));
    assert!(app.overlays.dialog.is_none());
    let saved = service.load_index();
    assert_eq!(saved.projects[0].system_prompt, "第一行\n第二行");
    assert_eq!(saved.projects[1].system_prompt, "另一个提示词");
    assert_eq!(
        saved.system_prompt_for_session(&session_id),
        Some("另一个提示词")
    );

    app.ai_edit_prompt(Some("first"));
    assert_eq!(
        app.overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .text(),
        "第一行\n第二行"
    );
    app.overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .clear();
    app.run_dialog_action(DialogAction::SaveAiPrompt(Some("first".into())));
    assert!(service.load_index().projects[0].system_prompt.is_empty());
}

#[test]
fn global_prompt_dialog_persists_across_apps_and_cancel_does_not_save() {
    let fixture = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(fixture.service()).unwrap();
    app.ai_edit_prompt(None);
    app.overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .set_text("每次回答\n保持简洁");
    app.run_dialog_action(DialogAction::SaveAiPrompt(None));
    assert!(app.overlays.dialog.is_none());
    let settings = Arc::new(SettingsService::new(Some(
        app.settings.file_path().to_path_buf(),
    )));
    let mut reopened = App::with_settings(settings).unwrap();
    reopened.ai_edit_prompt(None);
    assert_eq!(
        reopened
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .text(),
        "每次回答\n保持简洁"
    );
    reopened
        .overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .set_text("取消修改");
    reopened.run_dialog_action(DialogAction::Dismiss);
    assert_eq!(
        reopened
            .settings
            .get(ai_runtime::GLOBAL_SYSTEM_PROMPT_KEY)
            .as_deref(),
        Some("每次回答\n保持简洁")
    );
    // An already-open app reads changes persisted by another app when editing again.
    app.settings
        .set(ai_runtime::GLOBAL_SYSTEM_PROMPT_KEY, "来自另一窗口");
    app.settings.flush().unwrap();
    reopened.ai_edit_prompt(None);
    assert_eq!(
        reopened
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .text(),
        "来自另一窗口"
    );
    reopened
        .overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .clear();
    reopened.ai_submit_prompt(None);
    assert_eq!(
        reopened
            .settings
            .get(ai_runtime::GLOBAL_SYSTEM_PROMPT_KEY)
            .as_deref(),
        Some("")
    );
}
