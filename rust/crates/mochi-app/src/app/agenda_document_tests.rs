//! 日程与关联文档的应用层路由测试。
use super::*;
use crate::ui::agenda::{self, document_chips, panel};
use mochi_core::agenda::{
    documents::{AgendaDocumentService, AncestorOptions},
    AgendaStore, GoalDraft, ProjectDraft, Source, TaskDraft, WishDraft,
};
use mochi_core::object_reference::{self as objects, ObjectScope};

struct Ids {
    goal: String,
    wish: String,
    project: String,
    task: String,
    second_task: String,
}

fn with_app(run: impl FnOnce(&mut App, &Path, &Path, &Ids)) {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    std::fs::create_dir_all(root.join(".mochi")).unwrap();
    let _cleanup = root_dir;
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    let file = root.join("note.mc");
    std::fs::write(&file, "# Note\n\nA paragraph.\n").unwrap();
    assert!(app.shell.open_file_with_mode(&file, true));
    let (ids, _) = AgendaStore::new(&root)
        .mutate(Source::User, |editor| {
            let project = editor.create_project(ProjectDraft {
                name: "Project".into(),
                ..Default::default()
            })?;
            let wish = editor.create_wish(WishDraft {
                title: "Wish".into(),
                project_id: Some(project.clone()),
                ..Default::default()
            })?;
            let goal = editor.create_goal(GoalDraft {
                title: "Goal".into(),
                wish_id: Some(wish.clone()),
                ..Default::default()
            })?;
            let task = editor.create_task(TaskDraft {
                title: "First task".into(),
                goal_id: Some(goal.clone()),
                ..Default::default()
            })?;
            let second_task = editor.create_task(TaskDraft {
                title: "Second task".into(),
                goal_id: Some(goal.clone()),
                ..Default::default()
            })?;
            Ok(Ids {
                project,
                wish,
                goal,
                task,
                second_task,
            })
        })
        .unwrap();
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.reload_schedule();
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    run(&mut app, &root, &file, &ids);
}

fn seed_picker_candidates(app: &mut App, root: &Path) {
    let candidates = objects::collect_candidates(root, None, None);
    let dialog = app.overlays.object_picker.as_mut().unwrap();
    dialog.state.update_candidates(candidates);
    dialog.loading = false;
}

fn panel_chip_point(app: &mut App, key: &str, detach: bool) -> (f32, f32) {
    app.paint(HWND::default()).unwrap();
    let max = app.sched.inspector_layout.max_panel_scroll();
    app.sched.view.panel.as_mut().unwrap().scroll = max;
    app.paint(HWND::default()).unwrap();
    let rect = app
        .sched
        .inspector_layout
        .entries
        .iter()
        .find_map(|(rect, hit)| match hit {
            agenda::Hit::Panel(panel::Hit::Document(document_chips::Hit::Open(path)))
                if !detach && path == key =>
            {
                Some(*rect)
            }
            agenda::Hit::Panel(panel::Hit::Document(document_chips::Hit::Detach(path)))
                if detach && path == key =>
            {
                Some(*rect)
            }
            _ => None,
        })
        .expect("attachment chip should be reachable after scrolling");
    (
        rect.left + if detach { rect.width() * 0.5 } else { 8.0 },
        (rect.top + rect.bottom) * 0.5,
    )
}

fn backlink_point(app: &mut App, id: &str, detach: bool) -> (f32, f32) {
    assert!(
        app.state.right_sidebar_visible(),
        "the document sidebar must be open before finding a backlink"
    );
    app.paint(HWND::default()).unwrap();
    let rect = app
        .panels
        .agenda_backlinks
        .iter()
        .find_map(|(rect, hit)| match hit {
            document_chips::Hit::Open(key) if !detach && key == id => Some(*rect),
            document_chips::Hit::Detach(key) if detach && key == id => Some(*rect),
            _ => None,
        })
        .expect("document backlink should have a visible hit target");
    (
        rect.left + if detach { rect.width() * 0.5 } else { 8.0 },
        (rect.top + rect.bottom) * 0.5,
    )
}

#[test]
fn mounted_chip_double_click_opens_its_document_and_x_unlinks() {
    with_app(|app, root, _, ids| {
        let other = root.join("attached.mc");
        std::fs::write(&other, "# Attached\n").unwrap();
        app.agenda_finish_document_mounts(&ids.task, std::slice::from_ref(&other));
        app.agenda_set_write_mode(true);
        assert!(app.agenda_open(&ids.task));
        app.agenda_set_write_mode(true);
        let (x, y) = panel_chip_point(app, "attached.mc", false);
        app.on_double_click(x, y);
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert_eq!(app.active_file_path().as_deref(), Some(other.as_path()));
        assert!(app.agenda_open(&ids.task));
        app.agenda_set_write_mode(true);
        let (x, y) = panel_chip_point(app, "attached.mc", true);
        app.agenda_panel_sidebar_click(x, y);
        let data = AgendaStore::new(root).load().unwrap();
        assert!(AgendaDocumentService::new(root)
            .docs_for_item(&data, &ids.task)
            .unwrap()
            .is_empty());
        assert!(other.is_file());
    });
}

#[test]
fn backlinks_locate_items_and_unlink_manual_or_inherited_relations() {
    with_app(|app, root, _, ids| {
        // 普通文档侧栏不提供日程页签；小记复用文档编辑器，并保留该入口。
        let quick_note = root.join("小记.mc");
        std::fs::write(&quick_note, "# Quick note\n").unwrap();
        app.state.view = WorkspaceView::QuickNote;
        assert!(app.ensure_quick_note_tab());
        let file = quick_note.as_path();
        let data = AgendaStore::new(root).load().unwrap();
        let service = AgendaDocumentService::new(root);
        service
            .attach_items(
                &data,
                file,
                std::slice::from_ref(&ids.task),
                AncestorOptions {
                    goals: true,
                    wishes: true,
                    projects: true,
                },
            )
            .unwrap();
        service
            .attach_items(
                &data,
                file,
                std::slice::from_ref(&ids.goal),
                AncestorOptions::default(),
            )
            .unwrap();
        app.state.view = WorkspaceView::QuickNote;
        app.state.ai_panel_open = true;
        app.sync_state();
        assert_eq!(app.right_panel_file_path().as_deref(), Some(file));
        assert!(app.state.right_panel_available(RightPanel::AgendaInspector));
        app.set_right_panel(RightPanel::AgendaInspector);
        let (x, y) = backlink_point(app, &ids.task, false);
        app.on_right_panel_click(x, y);
        assert_eq!(app.state.view, WorkspaceView::Schedule);
        assert_eq!(
            app.sched
                .view
                .panel
                .as_ref()
                .and_then(|panel| panel.record_id()),
            Some(ids.task.as_str())
        );
        app.sched.view.panel = None;
        app.sched.view.selected = None;
        app.state.view = WorkspaceView::QuickNote;
        app.sync_state();
        app.set_right_panel(RightPanel::AgendaInspector);
        let (x, y) = backlink_point(app, &ids.task, true);
        app.on_right_panel_click(x, y);
        let links = service.items_for_document(&data, file).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].item_id, ids.goal);
        assert!(links[0].manual);
        // An inherited-only link can also be removed directly with its own ×.
        service
            .attach_items(
                &data,
                file,
                std::slice::from_ref(&ids.second_task),
                AncestorOptions {
                    wishes: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let (x, y) = backlink_point(app, &ids.wish, true);
        app.on_right_panel_click(x, y);
        assert!(service.docs_for_item(&data, &ids.wish).unwrap().is_empty());
        assert_eq!(service.docs_for_item(&data, &ids.goal).unwrap().len(), 1);
    });
}

#[test]
fn tree_and_tab_context_menus_open_the_multi_item_picker() {
    with_app(|app, root, file, ids| {
        let tree = App::row_menu_items(0, file, false);
        let action = tree
            .iter()
            .find_map(|item| match &item.action {
                MenuAction::AgendaAttachDocument(path) if path == file => Some(item.action.clone()),
                _ => None,
            })
            .unwrap();
        app.run_menu_action(action);
        seed_picker_candidates(app, root);
        let dialog = app.overlays.object_picker.as_mut().unwrap();
        assert!(
            matches!(&dialog.purpose, object_picker_host::Purpose::AgendaItems(path) if path == file)
        );
        assert!(dialog.state.agenda_items_only);
        let layout = crate::ui::object_picker::layout(&dialog.state, app.renderer.viewport());
        assert_eq!(
            layout
                .scopes
                .iter()
                .map(|(_, scope)| *scope)
                .collect::<Vec<_>>(),
            ObjectScope::AGENDA
        );
        dialog.state.set_scope(ObjectScope::Todos);
        for id in [&ids.task, &ids.second_task] {
            let url = dialog
                .state
                .candidates
                .iter()
                .find(|candidate| {
                    mochi_core::object_reference::ObjectReference::parse(&candidate.url)
                        .and_then(|reference| reference.item_id)
                        .as_ref()
                        == Some(id)
                })
                .unwrap()
                .url
                .clone();
            dialog.state.toggle_url(&url);
        }
        dialog.state.ancestor_options = AncestorOptions {
            goals: true,
            wishes: true,
            projects: true,
        };
        let selected = dialog.state.selected_urls();
        app.finish_object_picker(Some(selected));
        let data = AgendaStore::new(root).load().unwrap();
        assert_eq!(
            AgendaDocumentService::new(root)
                .items_for_document(&data, file)
                .unwrap()
                .len(),
            5
        );
        assert_eq!(
            AgendaDocumentService::new(root)
                .docs_for_item(&data, &ids.project)
                .unwrap()
                .len(),
            1
        );
        let tab = app.shell.active_tab().unwrap();
        let tab_items = app.tab_context_menu_items(tab);
        let action = tab_items
            .iter()
            .find_map(|item| match &item.action {
                MenuAction::AgendaAttachDocument(path) if path == file => Some(item.action.clone()),
                _ => None,
            })
            .unwrap();
        app.run_menu_action(action);
        assert!(
            matches!(&app.overlays.object_picker.as_ref().unwrap().purpose, object_picker_host::Purpose::AgendaItems(path) if path == file)
        );
        assert_eq!(
            app.overlays
                .object_picker
                .as_ref()
                .unwrap()
                .state
                .selected_urls()
                .len(),
            2
        );
        assert_eq!(
            app.overlays
                .object_picker
                .as_ref()
                .unwrap()
                .state
                .ancestor_options,
            AncestorOptions {
                goals: true,
                wishes: true,
                projects: true
            }
        );
        app.finish_object_picker(None);
        assert_eq!(
            AgendaDocumentService::new(root)
                .items_for_document(&data, file)
                .unwrap()
                .len(),
            5
        );
    });
}

#[test]
fn automatic_documents_are_registered_visible_and_immediately_linked() {
    with_app(|app, root, _, ids| {
        assert!(app.agenda_open(&ids.task));
        app.agenda_pick_documents(&ids.task);
        assert!(
            matches!(&app.overlays.object_picker.as_ref().unwrap().purpose, object_picker_host::Purpose::AgendaDocuments(id) if id == &ids.task)
        );
        app.agenda_generate_document();
        app.agenda_generate_document();
        let data = AgendaStore::new(root).load().unwrap();
        let service = AgendaDocumentService::new(root);
        let mounts = service.docs_for_item(&data, &ids.task).unwrap();
        assert_eq!(mounts.len(), 2);
        assert!(mounts
            .iter()
            .all(|mount| mount.document_path.contains("日程待办/待办事项/")
                && mount.document_path.ends_with(".mc")));
        let libraries = &app.shell.workspace().unwrap().libraries;
        assert_eq!(
            libraries
                .iter()
                .filter(|library| library.kind == "knowledge-base" && library.name == "日程待办")
                .count(),
            1
        );
        let text = service
            .document_absolute_path(&mounts[0])
            .map(std::fs::read_to_string)
            .unwrap()
            .unwrap();
        assert!(text.starts_with("# First task\n"));
        app.finish_object_picker(None);
        assert_eq!(service.docs_for_item(&data, &ids.task).unwrap().len(), 2);
    });
}

#[test]
fn clicking_outside_the_schedule_dialog_closes_it_but_keeps_typed_drafts() {
    with_app(|app, _, _, ids| {
        app.state.view = WorkspaceView::Schedule;
        app.agenda_set_write_mode(false);
        assert!(app.agenda_open(&ids.task));
        app.agenda_set_write_mode(false);
        app.paint(HWND::default()).unwrap();
        assert!(app.agenda_read_popup_active());
        let outside = (4.0, app.renderer.viewport().bottom - 4.0);
        assert!(!app.agenda_read_popup_rect().contains(outside.0, outside.1));
        // Edits to an existing record are committed, then the dialog closes.
        app.sched
            .view
            .panel
            .as_mut()
            .unwrap()
            .field_mut(panel::Field::Title)
            .unwrap()
            .set_text("Renamed by outside click");
        app.on_click(outside.0, outside.1);
        assert!(!app.agenda_read_popup_active());
        let data = AgendaStore::new(&app.shell.workspace().unwrap().root)
            .load()
            .unwrap();
        assert!(data
            .tasks
            .iter()
            .any(|task| task.id == ids.task && task.title == "Renamed by outside click"));

        // A new draft with typed content survives an accidental outside click.
        app.agenda_new(mochi_core::agenda::Kind::Task, None, None);
        app.agenda_set_write_mode(false);
        app.paint(HWND::default()).unwrap();
        assert!(app.agenda_read_popup_active());
        app.on_click(outside.0, outside.1);
        assert!(!app.agenda_read_popup_active(), "an untouched draft closes");
        app.agenda_new(mochi_core::agenda::Kind::Task, None, None);
        app.agenda_set_write_mode(false);
        app.sched
            .view
            .panel
            .as_mut()
            .unwrap()
            .field_mut(panel::Field::Title)
            .unwrap()
            .set_text("Typed draft");
        app.paint(HWND::default()).unwrap();
        app.on_click(outside.0, outside.1);
        assert!(app.agenda_read_popup_active(), "typed drafts are kept");
    });
}
