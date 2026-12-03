use super::*;

fn with_editor(source: &str, test: impl FnOnce(&mut App, &Path, &Path)) {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let fixture = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(fixture.service()).unwrap();
    let root = app.settings.file_path().parent().unwrap().to_path_buf();
    app.shell.open_workspace(&root, || {}).unwrap();
    let note = root.join("正在编辑.md");
    std::fs::write(&note, source).unwrap();
    assert!(app.shell.open_file(&note));
    app.state.view = WorkspaceView::Editor;
    app.focus = Focus::Main;
    app.editor_engaged = true;
    app.renderer.prepare_snapshot(1280, 900, 96.0).unwrap();
    app.sync_state();
    app.paint(HWND::default()).unwrap();
    test(&mut app, &root, &note);
}

fn drop_at(app: &mut App, paths: Vec<PathBuf>, offset: usize, source: bool) -> Request {
    if app.shell.active().unwrap().source_mode() != source {
        app.toggle_source_mode();
    }
    app.shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(offset, false);
    app.paint(HWND::default()).unwrap();
    let buffer = app.shell.active().unwrap().buffer().unwrap();
    let caret = if source {
        app.source
            .caret_rect(app.editor_area, buffer, app.shell.active_scroll())
    } else {
        app.doc
            .caret_rect(app.editor_area, buffer, app.shell.active_scroll())
            .unwrap()
    };
    // 拖放位置与已有选区不同，确保选择动作后不会使用当前选区。
    let buffer = app.shell.active_buffer_mut().unwrap();
    buffer.set_cursor(0, false);
    buffer.set_cursor(buffer.text().len(), true);
    app.on_dropped_files(paths, caret.left + 0.1, (caret.top + caret.bottom) * 0.5);
    match &app
        .overlays
        .dialog
        .as_ref()
        .expect("document action chooser")
        .dismiss
    {
        DialogAction::DocumentDrop { request, .. } => (**request).clone(),
        _ => panic!("wrong drop route"),
    }
}

fn choose(app: &mut App, action: Action) -> DialogAction {
    let selected = app.overlays.dialog.as_ref().unwrap().buttons.iter().find(|button| {
        matches!(button.action, DialogAction::DocumentDrop { action: candidate, .. } if candidate == action)
    }).expect("available drop action").action.clone();
    app.run_dialog_action(selected.clone());
    selected
}

#[test]
fn native_document_drop_cancel_preserves_selection_revision_source_and_undo() {
    let original = "前文\n\n正在编辑的内容\n\n后文";
    with_editor(original, |app, root, note| {
        let source = root.join("外部报告.md");
        std::fs::write(&source, "# 外部报告").unwrap();
        let revision = app.shell.active().unwrap().buffer().unwrap().revision();
        let request = drop_at(app, vec![source.clone()], "前文\n\n".len(), false);
        assert_eq!(request.caret, "前文\n\n".len());
        assert!(app.overlays.global_import.is_none());
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.selection(), (0, original.len()));
        assert_eq!(buffer.revision(), revision);
        assert!(!buffer.dirty());
        assert!(app.on_edit_key(0x1b, false, false));
        assert!(app.overlays.dialog.is_none());
        let buffer = app.shell.active_buffer_mut().unwrap();
        assert_eq!(buffer.text(), original);
        assert_eq!(buffer.selection(), (0, original.len()));
        assert!(!buffer.undo());
        assert_eq!(std::fs::read_to_string(note).unwrap(), original);
        assert_eq!(std::fs::read_to_string(source).unwrap(), "# 外部报告");
    });
}

#[test]
fn native_drop_inserts_all_text_once_at_the_original_source_caret_with_one_undo() {
    let original = "前文后文";
    with_editor(original, |app, root, note| {
        let first = root.join("第一份.txt");
        let second = root.join("第二份.md");
        std::fs::write(&first, "第一份").unwrap();
        std::fs::write(&second, "第二份").unwrap();
        let request = drop_at(
            app,
            vec![first.clone(), first.clone(), second.clone()],
            "前文".len(),
            true,
        );
        assert_eq!(request.paths, vec![first.clone(), second.clone()]);
        assert_eq!(request.caret, "前文".len());
        let consumed = choose(app, Action::Content);
        assert!(app.overlays.dialog.is_none());
        assert!(app.overlays.global_import.is_none());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "前文第一份\n\n第二份后文"
        );
        app.run_dialog_action(consumed);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "前文第一份\n\n第二份后文"
        );
        let buffer = app.shell.active_buffer_mut().unwrap();
        assert!(buffer.undo());
        assert_eq!(buffer.text(), original);
        assert!(!buffer.undo());
        assert_eq!(std::fs::read_to_string(note).unwrap(), original);
        assert_eq!(std::fs::read_to_string(first).unwrap(), "第一份");
        assert_eq!(std::fs::read_to_string(second).unwrap(), "第二份");
    });
}

#[test]
fn rendered_drop_inserts_at_the_hit_caret_instead_of_after_the_line() {
    with_editor("前文后文", |app, root, _| {
        let source = root.join("内容.txt");
        std::fs::write(&source, "插入").unwrap();
        let request = drop_at(app, vec![source], "前文".len(), false);
        assert_eq!(request.caret, "前文".len());
        choose(app, Action::Content);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "前文插入后文"
        );
    });
}

#[test]
fn inserting_native_document_content_does_not_copy_persisted_block_ids() {
    with_editor("正文", |app, root, _| {
        let source = root.join("原生文档.mc");
        let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
        std::fs::write(
            &source,
            format!("{marker}\n插入内容\n\n```text\n{marker}\n```\n"),
        )
        .unwrap();
        drop_at(app, vec![source.clone()], 0, false);
        choose(app, Action::Content);
        let content = app.shell.active().unwrap().buffer().unwrap().text();
        assert!(content.starts_with("插入内容\n"));
        assert_eq!(
            content.matches(marker).count(),
            1,
            "a marker inside a code example is visible content"
        );
        assert!(std::fs::read_to_string(source).unwrap().starts_with(marker));
    });
}

#[test]
fn rendered_note_drop_inserts_visible_body_and_keeps_destination_frontmatter() {
    let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    let source = format!("---\ntitle: 来源标题\ntags: [source]\n---\n{marker}\n# 来源正文\n\n```yaml\n---\nkeep: code\n---\n```\n");
    for original in ["", "---\ntitle: 目标标题\ntags: [keep]\n---\n\n原正文"] {
        with_editor(original, |app, root, _| {
            let path = root.join("来源笔记.mc");
            std::fs::write(&path, &source).unwrap();
            let caret = original.find("原正文").unwrap_or(0);
            drop_at(app, vec![path.clone()], caret, false);
            choose(app, Action::Content);
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert!(buffer.text().starts_with(&original[..caret]));
            assert!(buffer.text().contains("# 来源正文"));
            assert!(buffer.text().contains("```yaml\n---\nkeep: code\n---\n```"));
            assert!(!buffer.text().contains("title: 来源标题"));
            assert!(!buffer.text().contains("tags: [source]"));
            assert!(!buffer.text().contains(marker));
            if original.is_empty() {
                assert!(buffer.text().starts_with("# 来源正文"));
                assert_eq!(
                    crate::ui::document::parse_ranged(buffer.text()).body_start,
                    0
                );
            } else {
                assert!(buffer
                    .text()
                    .starts_with("---\ntitle: 目标标题\ntags: [keep]\n---\n"));
                assert!(buffer.text().ends_with("原正文"));
            }
            assert_eq!(std::fs::read_to_string(path).unwrap(), source);
            let buffer = app.shell.active_buffer_mut().unwrap();
            assert!(buffer.undo());
            assert_eq!(buffer.text(), original);
            assert!(!buffer.undo());
        });
    }
}

#[test]
fn source_note_drop_preserves_frontmatter_markers_and_reference_source_bytes() {
    with_editor("前后", |app, root, _| {
        let path = root.join("来源笔记.mc");
        let source = "---\r\ntitle: 来源标题\r\n---\r\n<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->\r\n![图][image]\r\n\r\n[image]: ./source.png \"标题\"\r\n";
        std::fs::write(&path, source).unwrap();
        drop_at(app, vec![path.clone()], "前".len(), true);
        choose(app, Action::Content);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            format!("前{source}后")
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), source);
        let buffer = app.shell.active_buffer_mut().unwrap();
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "前后");
        assert!(!buffer.undo());
    });
}

#[test]
fn rendered_note_body_starting_with_a_rule_cannot_become_empty_target_metadata() {
    with_editor("", |app, root, _| {
        let path = root.join("来源笔记.md");
        let source =
            "---\ntitle: 来源标题\n---\n---\n\n可见正文\n\n```yaml\n---\ncode: keep\n---\n```";
        std::fs::write(&path, source).unwrap();
        drop_at(app, vec![path.clone()], 0, false);
        choose(app, Action::Content);
        let content = app.shell.active().unwrap().buffer().unwrap().text();
        let parsed = crate::ui::document::parse_ranged(content);
        assert_eq!(parsed.body_start, 0);
        assert!(parsed
            .blocks
            .iter()
            .any(|block| matches!(block.block, crate::ui::document::Block::Divider)));
        assert!(content.contains("可见正文"));
        assert!(content.contains("```yaml\n---\ncode: keep\n---\n```"));
        assert!(!content.contains("title: 来源标题"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    });
}

#[test]
fn inserted_document_link_opens_the_original_file_including_escaped_path_characters() {
    with_editor("前后", |app, root, _| {
        let source = root.join("报告 [终稿] #1%.md");
        std::fs::write(&source, "# 原文档").unwrap();
        drop_at(app, vec![source.clone()], "前".len(), false);
        choose(app, Action::Link);
        let content = app.shell.active().unwrap().buffer().unwrap().text();
        let start = content.find("(<").unwrap() + 2;
        let end = start + content[start..].find(">)").unwrap();
        let url = content[start..end].to_owned();
        app.open_link(&url);
        assert_eq!(
            app.active_file_path().unwrap().canonicalize().unwrap(),
            source.canonicalize().unwrap()
        );
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "# 原文档"
        );
        assert_eq!(std::fs::read_to_string(source).unwrap(), "# 原文档");
    });
}

#[test]
fn rendered_drop_after_atomic_blocks_preserves_the_original_source_and_one_undo() {
    for atom in [
        "```rs\nlet value = 1;\n```",
        "| 名称 | 值 |\n| --- | --- |\n| 原值 | 1 |",
        "$$\nx+y\n$$",
    ] {
        with_editor(atom, |app, root, _| {
            let source = root.join("内容.txt");
            std::fs::write(&source, "新 | 内容").unwrap();
            let request = drop_at(app, vec![source], atom.len(), false);
            assert_eq!(request.caret, atom.len());
            choose(app, Action::Content);
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            let parsed = crate::ui::document::parse_ranged(buffer.text());
            let original = parsed
                .blocks
                .iter()
                .find(|block| block.block.has_outer_caret())
                .unwrap();
            assert_eq!(&buffer.text()[original.start..original.end], atom);
            assert!(buffer.text().ends_with("新 | 内容"));
            let buffer = app.shell.active_buffer_mut().unwrap();
            assert!(buffer.undo());
            assert_eq!(buffer.text(), atom);
            assert!(!buffer.undo());
        });
    }
}

#[test]
fn native_drop_targets_the_document_in_an_unfocused_workspace_pane() {
    with_editor("左侧原文", |app, root, note| {
        let first_tab = app.shell.active_tab_id().unwrap();
        let first_pane = app.split.layout.focused_pane;
        let second = root.join("右侧文档.md");
        let source = root.join("拖入内容.txt");
        std::fs::write(&second, "右侧原文").unwrap();
        std::fs::write(&source, "插入").unwrap();
        assert!(app.shell.open_file_with_mode(&second, true));
        let second_tab = app.shell.active_tab_id().unwrap();
        app.sync_state();
        assert!(app.split_workspace(
            crate::workspace_layout::SplitDirection::Right,
            Some(second_tab)
        ));
        app.paint(HWND::default()).unwrap();
        let second_pane = app.split.layout.focused_pane;
        app.shell.active_buffer_mut().unwrap().set_cursor(0, false);
        app.paint(HWND::default()).unwrap();
        let caret = app
            .doc
            .caret_rect(
                app.editor_area,
                app.shell.active().unwrap().buffer().unwrap(),
                app.shell.active_scroll(),
            )
            .unwrap();
        assert!(app.focus_workspace_pane(first_pane));
        assert!(app.select_workspace_tab(first_pane, first_tab));
        app.paint(HWND::default()).unwrap();
        app.on_dropped_files(
            vec![source],
            caret.left + 0.1,
            (caret.top + caret.bottom) * 0.5,
        );
        assert_eq!(app.split.layout.focused_pane, second_pane);
        assert_eq!(app.active_file_path().as_deref(), Some(second.as_path()));
        choose(app, Action::Content);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "插入右侧原文"
        );
        let index = app.shell.tab_index_by_id(first_tab).unwrap();
        assert_eq!(app.shell.tabs()[index].buffer().unwrap().text(), "左侧原文");
        assert_eq!(std::fs::read_to_string(note).unwrap(), "左侧原文");
    });
}

#[test]
fn native_drop_in_an_unfocused_ai_pane_remains_an_ai_attachment() {
    with_editor("正文", |app, root, _| {
        let original_pane = app.split.layout.focused_pane;
        let source = root.join("附件.pdf");
        std::fs::write(&source, b"pdf fixture").unwrap();
        assert!(app.split_workspace(
            crate::workspace_layout::SplitDirection::Right,
            Some(split::AI_TAB)
        ));
        let ai_pane = app.split.layout.focused_pane;
        app.paint(HWND::default()).unwrap();
        app.ai_activate_surface(ai_surfaces::Surface::Page);
        let input = app.ai.layout.rect_of(assistant::Hit::Input).unwrap();
        assert!(app.focus_workspace_pane(original_pane));
        app.paint(HWND::default()).unwrap();
        app.on_dropped_files(vec![source.clone()], input.left + 10.0, input.top + 10.0);
        assert_eq!(app.split.layout.focused_pane, ai_pane);
        assert!(app.overlays.dialog.is_none());
        assert!(app.overlays.global_import.is_none());
        app.ai_activate_surface(ai_surfaces::Surface::Page);
        assert_eq!(app.ai.panel.pending_files, vec![source]);
    });
}

#[test]
fn source_mode_image_only_drop_keeps_the_original_import_route() {
    with_editor("正文", |app, root, _| {
        let image = root.join("原图.png");
        std::fs::write(&image, b"fixture image").unwrap();
        app.toggle_source_mode();
        app.paint(HWND::default()).unwrap();
        let area = app.editor_area;
        app.on_dropped_files(vec![image], area.left + 20.0, area.top + 30.0);
        assert!(app.overlays.dialog.is_none());
        assert!(app.overlays.global_import.is_some());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), "正文");
        app.import_picker_action(crate::ui::import_picker::Hit::Cancel);
    });
}

#[test]
fn inserted_markdown_images_resolve_from_the_original_document_directory() {
    with_editor("正文", |app, root, _| {
        let external = root.join("外部资料");
        std::fs::create_dir_all(&external).unwrap();
        let source = external.join("图文.md");
        let image = external.join("图片 #1.png");
        std::fs::write(&image, b"fixture image").unwrap();
        std::fs::write(&source, "![原图](<图片%20%231.png?size=2#preview>)").unwrap();
        drop_at(app, vec![source], 0, false);
        choose(app, Action::Content);
        let content = app.shell.active().unwrap().buffer().unwrap().text();
        let parsed = crate::ui::document::parse_ranged(content);
        let reference = parsed
            .blocks
            .iter()
            .find_map(|block| match &block.block {
                crate::ui::document::Block::Image { src, .. } => Some(src),
                _ => None,
            })
            .unwrap();
        let resolved = crate::ui::document::resolve_image_src(reference, Some(root));
        assert_eq!(
            PathBuf::from(resolved).canonicalize().unwrap(),
            image.canonicalize().unwrap()
        );
        assert_eq!(std::fs::read(image).unwrap(), b"fixture image");
    });
}

#[test]
fn multiple_document_contents_keep_reference_resources_separate_from_the_destination() {
    let original = "目标正文\n\n![目标][same]\n\n[same]: ./原图.png \"目标标题\"\n";
    with_editor(original, |app, root, _| {
        let destination_image = root.join("原图.png");
        std::fs::write(&destination_image, b"destination image").unwrap();
        let first_directory = root.join("来源甲");
        let second_directory = root.join("来源乙");
        std::fs::create_dir_all(&first_directory).unwrap();
        std::fs::create_dir_all(&second_directory).unwrap();
        let first_image = first_directory.join("image.png");
        let second_image = second_directory.join("image.png");
        std::fs::write(&first_image, b"first image").unwrap();
        std::fs::write(&second_image, b"second image").unwrap();
        let first = first_directory.join("图文.md");
        let second = second_directory.join("图文.md");
        let first_content = "[same]: ./image.png?source=first#view \"甲标题\"\n\n![甲图][same]\n\n[甲链接][same]\n\n[same]: ./wrong-second.png \"错误副本一\"\n\n[same]: ./wrong-third.png \"错误副本二\"\n\n";
        let second_content =
            "[same]: ./image.png?source=second#view \"乙标题\"\n\n![same][]\n\n[same]\n\n";
        std::fs::write(&first, first_content).unwrap();
        std::fs::write(&second, second_content).unwrap();
        drop_at(app, vec![first.clone(), second.clone()], 0, false);
        choose(app, Action::Content);
        let content = app.shell.active().unwrap().buffer().unwrap().text();
        // 在目标定义之前插入，来源定义也不能重新绑定目标既有引用。
        assert_eq!(content.matches("[same]:").count(), 1);
        let images = pulldown_cmark::Parser::new_ext(content, pulldown_cmark::Options::all())
            .filter_map(|event| match event {
                pulldown_cmark::Event::Start(pulldown_cmark::Tag::Image {
                    dest_url,
                    title,
                    ..
                }) => Some((dest_url.to_string(), title.to_string())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(images.len(), 3);
        for (path, title) in [
            (&destination_image, "目标标题"),
            (&first_image, "甲标题"),
            (&second_image, "乙标题"),
        ] {
            let (url, _) = images
                .iter()
                .find(|(_, candidate)| candidate == title)
                .unwrap_or_else(|| {
                    panic!("missing title {title:?}; images={images:#?}; content={content}")
                });
            let resolved = crate::ui::document::resolve_image_src(url, Some(root));
            assert_eq!(
                PathBuf::from(resolved).canonicalize().unwrap(),
                path.canonicalize().unwrap()
            );
        }
        assert!(content.contains("![甲图]("));
        assert!(content.contains("[甲链接]("));
        assert!(content.contains("![same]("));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), first_content);
        assert_eq!(std::fs::read_to_string(&second).unwrap(), second_content);
        let buffer = app.shell.active_buffer_mut().unwrap();
        assert!(buffer.undo());
        assert_eq!(buffer.text(), original);
        assert!(!buffer.undo());
    });
}

#[test]
fn excessive_duplicate_reference_definitions_leave_the_destination_untouched() {
    let original = "目标正文\n\n![目标][same]\n\n[same]: ./target.png \"目标标题\"\n";
    with_editor(original, |app, root, note| {
        let source = root.join("重复定义.md");
        let mut content = String::new();
        for index in 0..9 {
            content.push_str(&format!(
                "[same]: ./resource-{index}.png \"来源 {index}\"\n\n"
            ));
        }
        content.push_str("![来源][same]\n");
        std::fs::write(&source, &content).unwrap();
        let revision = app.shell.active().unwrap().buffer().unwrap().revision();
        drop_at(app, vec![source.clone()], 0, false);
        choose(app, Action::Content);
        assert!(app.overlays.dialog.as_ref().unwrap().error.contains("定义"));
        assert_eq!(
            app.overlays.dialog.as_ref().unwrap().description,
            app.overlays.dialog.as_ref().unwrap().error
        );
        let buffer = app.shell.active_buffer_mut().unwrap();
        assert_eq!(buffer.text(), original);
        assert_eq!(buffer.selection(), (0, original.len()));
        assert_eq!(buffer.revision(), revision);
        assert!(!buffer.dirty());
        assert!(!buffer.undo());
        assert_eq!(std::fs::read_to_string(note).unwrap(), original);
        assert_eq!(std::fs::read_to_string(source).unwrap(), content);
        app.on_edit_key(0x1b, false, false);
        assert!(app.overlays.dialog.is_none());
    });
}

#[test]
fn mixed_documents_images_and_binary_files_offer_link_and_import_without_losing_items() {
    with_editor("前后", |app, root, _| {
        let pdf = root.join("报告 [终稿] #1.pdf");
        let image = root.join("图片.png");
        let text = root.join("说明.txt");
        let pdf_bytes = b"%PDF-1.7\0binary";
        std::fs::write(&pdf, pdf_bytes).unwrap();
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(&text, "text").unwrap();
        let request = drop_at(
            app,
            vec![pdf.clone(), image.clone(), pdf.clone(), text.clone()],
            "前".len(),
            false,
        );
        assert_eq!(request.paths.len(), 3);
        assert!(app
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .buttons
            .iter()
            .all(|button| {
                !matches!(
                    button.action,
                    DialogAction::DocumentDrop {
                        action: Action::Content,
                        ..
                    }
                )
            }));
        choose(app, Action::Link);
        let content = app.shell.active().unwrap().buffer().unwrap().text();
        assert!(content.starts_with("前[报告 \\[终稿\\] #1.pdf](<file:///"));
        assert!(content.ends_with(">)后"));
        assert_eq!(content.matches("](<file:///").count(), 3);
        assert!(content.contains("%23"));
        assert!(!root.join("assets").exists());
        assert_eq!(std::fs::read(pdf).unwrap(), pdf_bytes);
        assert_eq!(std::fs::read(image).unwrap(), b"image");
        assert_eq!(std::fs::read_to_string(text).unwrap(), "text");
    });
}

#[test]
fn import_action_reuses_destination_picker_and_cancel_leaves_the_note_unchanged() {
    with_editor("保留正文", |app, root, _| {
        let source = root.join("外部文档.pdf");
        std::fs::write(&source, b"binary").unwrap();
        drop_at(app, vec![source.clone(), source.clone()], 0, false);
        choose(app, Action::Import);
        assert!(app.overlays.dialog.is_none());
        assert!(app.overlays.global_import.is_some());
        assert!(app
            .overlays
            .global_import
            .as_ref()
            .unwrap()
            .view
            .summary
            .contains("外部文档.pdf"));
        app.import_picker_action(crate::ui::import_picker::Hit::Cancel);
        assert!(app.overlays.global_import.is_none());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "保留正文"
        );
        assert_eq!(std::fs::read(source).unwrap(), b"binary");
    });
}

#[test]
fn changed_document_or_missing_source_rejects_the_entire_insertion() {
    with_editor("原文", |app, root, _| {
        let source = root.join("内容.txt");
        let missing = root.join("稍后删除.txt");
        std::fs::write(&source, "第一份").unwrap();
        std::fs::write(&missing, "第二份").unwrap();
        drop_at(app, vec![source.clone()], 0, false);
        app.shell.active_buffer_mut().unwrap().insert("新");
        let changed = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        choose(app, Action::Content);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            changed
        );
        assert!(!app.overlays.dialog.as_ref().unwrap().error.is_empty());
        assert_eq!(
            app.overlays.dialog.as_ref().unwrap().description,
            app.overlays.dialog.as_ref().unwrap().error
        );
        app.on_edit_key(0x1b, false, false);
        drop_at(app, vec![source, missing.clone()], 0, false);
        std::fs::remove_file(missing).unwrap();
        choose(app, Action::Content);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            changed
        );
        assert!(!app.overlays.dialog.as_ref().unwrap().error.is_empty());
    });
}

#[test]
fn readonly_and_non_editor_destinations_keep_the_existing_import_route() {
    with_editor("只读正文", |app, root, note| {
        let source = root.join("外部文档.txt");
        std::fs::write(&source, "source").unwrap();
        let original = std::fs::metadata(note).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        std::fs::set_permissions(note, readonly).unwrap();
        let area = app.editor_area;
        app.on_dropped_files(vec![source.clone()], area.left + 20.0, area.top + 30.0);
        std::fs::set_permissions(note, original).unwrap();
        assert!(app.overlays.dialog.is_none());
        assert!(app.overlays.global_import.is_some());
        app.import_picker_action(crate::ui::import_picker::Hit::Cancel);
        app.state.view = WorkspaceView::Home;
        app.paint(HWND::default()).unwrap();
        app.on_dropped_files(vec![source], 900.0, 700.0);
        assert!(app.overlays.dialog.is_none());
        assert!(app.overlays.global_import.is_some());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "只读正文"
        );
        app.import_picker_action(crate::ui::import_picker::Hit::Cancel);
    });
}

#[test]
fn document_drop_choices_have_keyboard_navigation_and_fit_the_existing_dialog() {
    with_editor("正文", |app, root, _| {
        let source = root.join("资料.md");
        std::fs::write(&source, "content").unwrap();
        drop_at(app, vec![source], 0, false);
        assert_eq!(app.overlays.dialog.as_ref().unwrap().hover, Some(0));
        app.on_edit_key(0x09, false, false);
        assert_eq!(app.overlays.dialog.as_ref().unwrap().hover, Some(1));
        app.on_edit_key(0x09, true, false);
        assert_eq!(app.overlays.dialog.as_ref().unwrap().hover, Some(0));
        let preview = std::env::var_os("MOCHI_DOCUMENT_DROP_PREVIEW").map(PathBuf::from);
        if let Some(directory) = &preview {
            std::fs::create_dir_all(directory).unwrap();
        }
        for (name, width, height, dpi, dark) in [
            ("light", 1280, 900, 96.0, false),
            ("dark", 1280, 900, 96.0, true),
            ("narrow", 680, 520, 96.0, false),
        ] {
            app.state.dark = dark;
            let snapshot = app.renderer.prepare_snapshot(width, height, dpi).unwrap();
            app.paint(HWND::default()).unwrap();
            let dialog = app.overlays.dialog.as_ref().unwrap();
            let rect = dialog.rect(app.renderer.viewport());
            let (_, _, _, buttons, _) = dialog.parts(app.renderer.viewport());
            assert!(
                buttons
                    .iter()
                    .all(|button| button.left >= rect.left + 24.0
                        && button.right <= rect.right - 24.0)
            );
            if let Some(directory) = &preview {
                app.renderer
                    .save_snapshot(
                        &snapshot,
                        &directory.join(format!("document-drop-{name}.png")),
                    )
                    .unwrap();
            }
        }
        app.on_edit_key(0x27, false, false);
        app.on_edit_key(0x0d, false, false);
        assert!(app.overlays.dialog.is_none());
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("](<file:///"));
    });
}
