use super::*;
use ui::Hit;

struct TestApp {
    app: App,
    _root: tempfile::TempDir,
}

impl std::ops::Deref for TestApp {
    type Target = App;

    fn deref(&self) -> &Self::Target {
        &self.app
    }
}

impl std::ops::DerefMut for TestApp {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.app
    }
}

#[test]
fn workflow_node_menus_use_rendered_button_or_pointer_at_any_zoom() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    let p = *crate::ui::theme::tokens().palette(false);
    for dpi in [96., 144.] {
        let snapshot = app.renderer.prepare_snapshot(1800, 1200, dpi).unwrap();
        let area = app.renderer.viewport();
        let save = |app: &mut App, list: &crate::ui::draw::DrawList, name: &str| {
            if let Some(dir) = std::env::var_os("MOCHI_WORKFLOW_TEST_ARTIFACTS") {
                app.renderer
                    .present(HWND::default(), p.background, list)
                    .unwrap();
                app.renderer
                    .save_snapshot(&snapshot, &PathBuf::from(dir).join(name))
                    .unwrap();
            }
        };
        app.workflows.view = ui::State::default();
        let mut list = crate::ui::draw::DrawList::new();
        ui::paint(&mut list, area, &mut app.workflows.view, false, &p);
        save(&mut app, &list, &format!("automation-title-{dpi}.png"));
        for zoom in [0.65, 1., 1.5] {
            let mut flow = core::Workflow::blank();
            flow.nodes = vec![core::Node::new("ai", "ai", 120., 100.)];
            flow.nodes[0].inputs = serde_json::json!({"prompt":"请整理以下资料"});
            flow.edges.clear();
            app.workflows.view.open(core::SavedWorkflow {
                definition: flow,
                revision: 1,
                approved: true,
                enabled: false,
                updated_at: 0,
            });
            app.workflows.view.palette = false;
            app.workflows.view.needs_fit = false;
            app.workflows.view.zoom = zoom;
            app.workflows.view.pan = (36., 24.);
            let mut list = crate::ui::draw::DrawList::new();
            ui::paint(&mut list, area, &mut app.workflows.view, false, &p);
            let button = app
                .workflows
                .view
                .hits
                .iter()
                .find(|(_, hit)| *hit == Hit::NodeMenu(0))
                .unwrap()
                .0;
            let card = app
                .workflows
                .view
                .node_rect(&app.workflows.view.graph().unwrap().nodes[0]);
            app.workflows_click(
                button.left + button.width() / 2.,
                button.top + button.height() / 2.,
            );
            let menu = app.overlays.menu.as_ref().unwrap();
            assert_eq!(menu.rect.left, button.left, "dpi={dpi}, zoom={zoom}");
            assert_eq!(menu.rect.top, button.bottom + 4., "dpi={dpi}, zoom={zoom}");
            assert!(menu.rect.top < card.bottom);
            menu.paint(&mut list, &p);
            save(&mut app, &list, &format!("node-menu-{dpi}-{zoom}.png"));
            for (x, y) in [
                (card.left + 80. * zoom, card.top + 20. * zoom),
                (button.left + 2., button.top + 2.),
            ] {
                app.overlays.menu = None;
                app.workflows_context_menu(x, y);
                let menu = app.overlays.menu.as_ref().unwrap();
                assert_eq!((menu.rect.left, menu.rect.top), (x, y));
                assert_eq!(app.workflows.view.selected_node, Some(0));
                assert!(menu
                    .items
                    .iter()
                    .any(|item| matches!(item.action, MenuAction::WorkflowAction(Hit::Duplicate))));
            }
            app.overlays.menu = None;
            app.workflows.view.hits = vec![(
                Rect::from_size(area.right - 10., area.bottom - 10., 10., 10.),
                Hit::Node(0),
            )];
            app.workflows_context_menu(area.right - 2., area.bottom - 2.);
            let menu = app.overlays.menu.as_ref().unwrap();
            assert!(menu.rect.right <= area.right && menu.rect.bottom <= area.bottom);
        }
    }
}

fn fixture() -> TestApp {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let cleanup = root_dir;
    let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
    let mut app = App::with_settings(settings).unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    app.workflows.root = Some(root.clone());
    app.workflows.store = Some(Store::open(&root).unwrap());
    app.state.view = WorkspaceView::Automations;
    app.renderer.prepare_snapshot(1280, 800, 96.).unwrap();
    app.workflows_action(Hit::New).unwrap();
    app.workflows_action(Hit::Back).unwrap();
    app.workflows_refresh();
    TestApp {
        app,
        _root: cleanup,
    }
}

#[test]
fn workflow_context_menu_follows_pointer_but_more_button_stays_anchored() {
    let mut app = fixture();
    let card = Rect::from_size(200., 100., 300., 190.);
    let more = Rect::from_size(450., 118., 28., 28.);
    app.workflows.view.hits = vec![(card, Hit::Open(0)), (more, Hit::WorkflowMenu(0))];
    for (x, y) in [(240., 180.), (460., 125.)] {
        app.workflows_context_menu(x, y);
        let menu = app.overlays.menu.as_ref().unwrap();
        assert_eq!((menu.rect.left, menu.rect.top), (x, y));
        assert!(menu.items.iter().any(|item| matches!(
            &item.action,
            MenuAction::WorkflowAction(Hit::AttachToAssistant(_))
        )));
    }
    app.workflows_action(Hit::WorkflowMenu(0)).unwrap();
    let menu = app.overlays.menu.as_ref().unwrap();
    assert_eq!(menu.rect.left, more.left);
    assert_eq!(menu.rect.top, more.bottom + 4.);
    app.workflows.view.hits = vec![(Rect::from_size(1200., 700., 80., 100.), Hit::Open(0))];
    app.workflows_context_menu(1275., 795.);
    let menu = app.overlays.menu.as_ref().unwrap();
    assert!(menu.rect.right <= 1280. && menu.rect.bottom <= 800.);
}

#[test]
fn workflow_attachment_opens_companion_preserves_draft_and_deduplicates_snapshot() {
    let mut app = fixture();
    let id = app.workflows.view.workflows[0].id.clone();
    app.ai_focus_surface(ai_surfaces::Surface::Companion);
    app.ai.panel.input.set_text("请检查这个流程");
    app.state.ai_panel_open = false;
    app.workflows_action(Hit::AttachToAssistant(id.clone()))
        .unwrap();
    assert!(app.state.ai_panel_open);
    assert_eq!(app.state.right_panel, RightPanel::Assistant);
    assert_eq!(app.focus, Focus::AiInput);
    assert_eq!(app.ai.panel.input.text(), "请检查这个流程");
    assert!(app.ai.panel.pending_files.is_empty());
    assert_eq!(app.ai.panel.pending_selections.len(), 1);
    let attached = app.ai.panel.pending_selections[0].clone();
    let context = assistant::context::SelectionContext::from_value(&attached).unwrap();
    let snapshot: core::SavedWorkflow = serde_json::from_str(&context.text).unwrap();
    assert_eq!(context.workflow_id(), Some(id.as_str()));
    assert_eq!(snapshot.definition.id, id);
    app.workflows_action(Hit::AttachToAssistant(id.clone()))
        .unwrap();
    assert_eq!(app.ai.panel.pending_selections, vec![attached.clone()]);
    let prompt = App::ai_selection_prompt(&app.ai.panel.pending_selections, "检查流程").unwrap();
    assert!(prompt.contains("workflow_get"));
    assert!(prompt.contains(&context.text));
    assert!(app.ai_locate_selection_value(&attached));
    assert_eq!(app.workflows.view.draft.as_ref().unwrap().id, id);
    let mut flow = snapshot.definition;
    flow.name = "修改后的工作流".into();
    app.workflows
        .store
        .as_ref()
        .unwrap()
        .save(&flow, Some(snapshot.revision))
        .unwrap();
    assert!(app.ai_locate_selection_value(&attached));
    assert_eq!(app.workflows.view.draft.as_ref().unwrap().name, flow.name);
    app.workflows.view.draft.as_mut().unwrap().name = "未保存草稿".into();
    app.workflows.view.dirty = true;
    assert!(app.ai_locate_selection_value(&attached));
    assert_eq!(
        app.workflows.view.draft.as_ref().unwrap().name,
        "未保存草稿"
    );
    app.workflows_action(Hit::AttachToAssistant(id)).unwrap();
    assert_eq!(app.ai.panel.pending_selections.len(), 2);
    assert_eq!(app.ai.panel.pending_selections[0], attached);
}
