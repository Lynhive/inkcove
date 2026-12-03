use super::*;
use crate::ui::doc_lens::{DocLens, PresentationTheme};

fn with_lens_workspace(run: impl FnOnce(&mut App, &Path)) {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let fixture = crate::test_support::SettingsFixture::new();
    let dir = fixture
        .service()
        .file_path()
        .parent()
        .unwrap()
        .join("lens_ws");
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = App::with_settings(fixture.service()).unwrap();
    app.shell.open_workspace(&dir, || {}).unwrap();
    app.state.view = WorkspaceView::Editor;
    app.focus = Focus::Main;
    app.renderer.prepare_snapshot(1280, 820, 96.0).unwrap();
    run(&mut app, &dir);
}

#[test]
fn three_lens_switcher_projects_mindmap_edits_and_reorders_chapters_losslessly() {
    with_lens_workspace(|app, dir| {
        let note_path = dir.join("组会汇报.mc");
        let source = "\
---
title: 分布式调度组会
---

# 分布式调度组会

导语：本周进展汇总。

## 架构设计
核心模块拆解：

- 任务窃取器
  - 本地双端队列
- 全局协调器

```rust
fn schedule_next(q: &Queue) -> usize {
    let step = 1;
    step + 1
}
```

## 压测实验
$$
T_{p99} = 1.8\\text{ms}
$$

````mochi-interactive
<!doctype html><html><head><meta name=\"mochi-interactive\" content=\"height=160\"></head><body><p id=\"val\">0</p><button id=\"inc\">+1</button><script>let c=0;document.getElementById('inc').onclick=()=>{document.getElementById('val').textContent=String(++c);};</script></body></html>
````
";
        std::fs::write(&note_path, source).unwrap();
        assert!(app.shell.open_file(&note_path));
        app.sync_state();
        app.paint(HWND::default()).unwrap();

        assert!(app.supports_doc_lens());
        assert_eq!(app.active_doc_lens(), DocLens::Manuscript);

        let switch_via_more = |app: &mut App, target: DocLens| {
            let more_rect = app.doc_lenses.more_rect;
            assert!(!more_rect.is_empty(), "three-dots button must be laid out");
            let (mx, my) = (
                (more_rect.left + more_rect.right) * 0.5,
                (more_rect.top + more_rect.bottom) * 0.5,
            );
            app.on_click(mx, my);
            app.end_drag_at(mx, my);
            assert!(
                app.overlays.menu.is_some(),
                "clicking three-dots opens popup menu"
            );
            let idx = app
                .overlays
                .menu
                .as_ref()
                .unwrap()
                .items
                .iter()
                .position(|it| it.action == MenuAction::SelectDocLens(target))
                .expect("lens option in three-dots menu");
            app.activate_menu_item(0, idx);
            app.paint(HWND::default()).unwrap();
        };

        // 1. 点击顶栏右侧「三个点」（`⋯`）菜单并切入思维导图视图
        switch_via_more(app, DocLens::MindMap);
        assert_eq!(app.active_doc_lens(), DocLens::MindMap);
        assert!(app.doc_lens_mindmap_active());

        // 2. 方向键向右选中第 1 章「架构设计」，直接输入改名为「系统总体架构」。
        assert!(app.mindmap_key(0x27, false, false)); // Right from root -> [0]
        assert_eq!(app.focus, Focus::Main);
        for ch in "系统总体架构".chars() {
            assert!(app.on_char(ch));
        }
        assert_eq!(app.focus, Focus::MindMapNode);
        app.on_edit_key(0x0d, false, false); // Enter commits inline edit
        assert_eq!(app.focus, Focus::Main);

        // 3. 在「系统总体架构」上按 Tab 新建子章节「容灾降级」
        assert!(app.mindmap_key(0x09, false, false));
        assert_eq!(app.focus, Focus::MindMapNode);
        app.active_mindmap_inline_field_mut()
            .unwrap()
            .set_text("容灾降级");
        app.on_edit_key(0x0d, false, false);
        assert_eq!(app.focus, Focus::Main);

        // 4. 拖拽第 2 章「压测实验」([1]) 到第 1 章「系统总体架构」([0]) 的上边缘，原位调换章节顺序。
        app.paint(HWND::default()).unwrap();
        let layout =
            crate::ui::mindmap_view::layout(app.active_mindmap_state().unwrap(), app.editor_area);
        let node_sec0 = layout.nodes.iter().find(|n| n.path == vec![0]).unwrap();
        let node_sec1 = layout.nodes.iter().find(|n| n.path == vec![1]).unwrap();
        let start_pt = (
            (node_sec1.rect.left + node_sec1.rect.right) * 0.5,
            (node_sec1.rect.top + node_sec1.rect.bottom) * 0.5,
        );
        let drop_before_sec0 = (
            (node_sec0.rect.left + node_sec0.rect.right) * 0.5,
            node_sec0.rect.top + 3.0,
        );
        app.on_click(start_pt.0, start_pt.1);
        assert!(app.update_mindmap_reparent_drag(drop_before_sec0.0, drop_before_sec0.1));
        app.end_drag_at(drop_before_sec0.0, drop_before_sec0.1);
        app.paint(HWND::default()).unwrap();

        // 5. 通过「三个点」切回「文稿」：验证章节顺序与标题已同步，且 Frontmatter、代码、公式与交互块保持不变。
        switch_via_more(app, DocLens::Manuscript);
        assert_eq!(app.active_doc_lens(), DocLens::Manuscript);

        let updated = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(updated.starts_with("---\ntitle: 分布式调度组会\n---\n"));
        let bench_pos = updated.find("## 压测实验").unwrap();
        let arch_pos = updated.find("## 系统总体架构").unwrap();
        let sub_pos = updated.find("### 容灾降级").unwrap();
        assert!(bench_pos < arch_pos && arch_pos < sub_pos);
        assert!(updated.contains("fn schedule_next(q: &Queue) -> usize"));
        assert!(updated.contains("T_{p99} = 1.8\\text{ms}"));
        assert!(updated.contains("mochi-interactive"));

        // 6. 通过「三个点」切换进入「演示」模式。
        switch_via_more(app, DocLens::Presentation);
        assert_eq!(app.active_doc_lens(), DocLens::Presentation);
        assert!(app.doc_lens_presentation_active());

        let tab_id = app.shell.active_tab_id().unwrap();
        assert_eq!(app.doc_lenses.tabs[&tab_id].slides.len(), 3);
        assert_eq!(app.doc_lenses.tabs[&tab_id].slide_index, 0);

        // 7. 方向键翻到第 2 页（「压测实验」，含 LaTeX 公式与运行中的 mochi-interactive 组件）。
        assert!(app.presentation_key(0x27, false, false)); // Right arrow -> slide 1
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.doc_lenses.tabs[&tab_id].slide_index, 1);

        // 直接在演示幻灯片中点击 mochi-interactive 按钮 `#inc`。
        let embed_start = app
            .doc
            .parsed()
            .blocks
            .iter()
            .find(|b| matches!(b.block, crate::ui::document::Block::Interactive(_)))
            .map(|b| b.start)
            .expect("live interactive block on slide");
        let embed_state = app.doc.embed_state_at(embed_start).unwrap();
        let btn = embed_state.element_by_id("inc").unwrap();
        let (entries, _, _) = embed_state.layout_entries(embed_state.last_area().unwrap());
        let (btn_rect, _) = entries
            .into_iter()
            .find(|(_, hit)| {
                *hit == crate::ui::interactive::Hit::Element(
                    btn,
                    crate::ui::interactive::Control::Button,
                )
            })
            .unwrap();
        let (bx, by) = (
            (btn_rect.left + btn_rect.right) * 0.5,
            (btn_rect.top + btn_rect.bottom) * 0.5,
        );
        app.on_click(bx, by);
        app.end_drag_at(bx, by);
        app.paint(HWND::default()).unwrap();
        let after_click_state = app.doc.embed_state_at(embed_start).unwrap();
        assert!(after_click_state.dom().text_content().contains('1'));

        // 8. 翻到第 3 页（「系统总体架构」，含代码块），验证代码行聚光灯、激光笔与配色切换。
        assert!(app.presentation_key(0x27, false, false)); // Right arrow -> slide 2
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.doc_lenses.tabs[&tab_id].slide_index, 2);

        let code_lines = app
            .doc
            .code_line_rects(app.editor_area, app.active_presentation_scroll());
        assert!(code_lines.len() >= 3);
        let (first_blk, first_ln, _, first_rect) = code_lines[0];
        let (cx, cy) = (
            (first_rect.left + first_rect.right) * 0.5,
            (first_rect.top + first_rect.bottom) * 0.5,
        );
        app.on_click(cx, cy);
        app.end_drag_at(cx, cy);
        assert!(app.doc_lenses.tabs[&tab_id].spotlight_enabled);
        assert_eq!(
            app.doc_lenses.tabs[&tab_id].spotlight_target,
            Some((first_blk, first_ln))
        );

        // 下方向键逐行推进聚光灯。
        assert!(app.presentation_key(0x28, false, false));
        assert_eq!(
            app.doc_lenses.tabs[&tab_id].spotlight_target,
            Some((first_blk, first_ln + 1))
        );

        // 按 `L` 开启激光笔并记录鼠标轨迹；按 `T` 切换砚池黑/宣纸白主题。
        assert!(app.presentation_key(0x4c, false, false));
        assert!(app.doc_lenses.tabs[&tab_id].laser_enabled);
        let _ = app.on_doc_lens_pointer_move(cx + 24.0, cy + 16.0);
        let _ = app.on_doc_lens_pointer_move(cx + 52.0, cy + 28.0);
        assert!(!app.doc_lenses.tabs[&tab_id].laser_trail.is_empty());

        assert!(app.presentation_key(0x54, false, false));
        assert_ne!(app.doc_lenses.tabs[&tab_id].theme, PresentationTheme::Auto);
        app.paint(HWND::default()).unwrap();

        // 第一次 Esc 关闭聚光灯与激光笔，第二次 Esc 返回 `[📝 文稿]`。
        assert!(app.presentation_key(0x1b, false, false));
        assert!(!app.doc_lenses.tabs[&tab_id].spotlight_enabled);
        assert!(!app.doc_lenses.tabs[&tab_id].laser_enabled);
        assert_eq!(app.active_doc_lens(), DocLens::Presentation);

        assert!(app.presentation_key(0x1b, false, false));
        assert_eq!(app.active_doc_lens(), DocLens::Manuscript);
    });
}

#[test]
fn standalone_mm_supports_direct_typing_and_sibling_reorder_without_modal() {
    with_lens_workspace(|app, dir| {
        let mm_path = dir.join("脑暴.mm");
        let xml = r#"<map version="1.0.1"><node TEXT="中心主题" ID="ID_0"><node TEXT="分支A" ID="ID_1" POSITION="right"/><node TEXT="分支B" ID="ID_2" POSITION="right"/></node></map>"#;
        std::fs::write(&mm_path, xml).unwrap();
        assert!(app.shell.open_file(&mm_path));
        app.sync_state();
        app.paint(HWND::default()).unwrap();

        // 方向键向右选中「分支A」，直接输入改写标题。
        assert!(app.mindmap_key(0x27, false, false));
        for ch in "新分支一".chars() {
            assert!(app.on_char(ch));
        }
        assert!(app.overlays.dialog.is_none());
        assert_eq!(app.focus, Focus::MindMapNode);
        app.on_edit_key(0x0d, false, false);
        assert_eq!(app.focus, Focus::Main);

        // Ctrl+Down 将「新分支一」下移到「分支B」之后。
        assert!(app.mindmap_key(0x28, false, true));
        let saved =
            mochi_core::mindmap::parse(&std::fs::read_to_string(&mm_path).unwrap()).unwrap();
        assert_eq!(saved.node_title(&[0]).as_deref(), Some("分支B"));
        assert_eq!(saved.node_title(&[1]).as_deref(), Some("新分支一"));
    });
}

#[test]
fn split_panes_keep_independent_lenses_and_adapt_narrow_deck_controls_and_sidebar_outline() {
    with_lens_workspace(|app, dir| {
        let note_path = dir.join("题目.mc");
        let source = "\
# Web1
### 1\\. 漏洞成因与考察本质
正文一
# 逆向2
### <strong>《Go 秘匣：碎片密钥与内嵌资源》</strong>
正文二
# 密码1
## <strong>解题过程</strong>
正文三
";
        std::fs::write(&note_path, source).unwrap();
        assert!(app.shell.open_file(&note_path));
        app.sync_state();
        app.paint(HWND::default()).unwrap();

        // 大纲剥离转义与 HTML 标签
        let headings: Vec<String> = app.doc.headings().iter().map(|h| h.text.clone()).collect();
        assert_eq!(
            headings,
            vec![
                "Web1",
                "1. 漏洞成因与考察本质",
                "逆向2",
                "《Go 秘匣：碎片密钥与内嵌资源》",
                "密码1",
                "解题过程",
            ]
        );

        // 连续向右拆分两次形成三分栏，分别展示同一篇文档的「文稿」「导图」「演示」三视图。
        let tab_id = app.shell.active_tab_id().unwrap();
        let pane_doc = app.split.layout.focused_pane;
        assert!(app.split_workspace(crate::workspace_layout::SplitDirection::Right, Some(tab_id)));
        let pane_map = app.split.layout.focused_pane;
        app.set_active_doc_lens(DocLens::MindMap);
        assert!(app.split_workspace(crate::workspace_layout::SplitDirection::Right, Some(tab_id)));
        let pane_deck = app.split.layout.focused_pane;
        app.set_active_doc_lens(DocLens::Presentation);
        app.paint(HWND::default()).unwrap();

        // 窄三分栏下演示舞台绝不越界，且溢出的聚光灯/激光笔/主题控制自动收纳进「三个点」菜单。
        let stage = &app.doc_lenses.stage_layout;
        assert!(stage.sheet_rect.left >= stage.stage_rect.left - 0.5);
        assert!(stage.sheet_rect.right <= stage.stage_rect.right + 0.5);
        assert!(stage.sheet_rect.bottom <= stage.stage_rect.bottom + 0.5);

        let more_rect = app.doc_lenses.more_rect;
        app.open_doc_lens_more_menu(more_rect);
        let menu_items = &app.overlays.menu.as_ref().unwrap().items;
        assert!(menu_items
            .iter()
            .any(|it| it.action == MenuAction::SelectDocLens(DocLens::Manuscript)));
        assert!(menu_items
            .iter()
            .any(|it| it.action
                == MenuAction::DeckAction(crate::ui::doc_lens::DeckHit::ToggleSpotlight)));
        app.overlays.menu = None;
        app.toolbar_menu = None;

        // 侧栏大纲在演示模式下仍保持完整 6 条干净标题，点击「密码1」直接翻到对应幻灯片。
        let (full_heads, _, _) = app.full_outline_for_non_manuscript().unwrap();
        assert_eq!(full_heads.len(), 6);
        assert_eq!(full_heads[3].text, "《Go 秘匣：碎片密钥与内嵌资源》");
        assert!(app.jump_lens_to_outline_heading(5)); // 「解题过程」
        assert_eq!(app.doc_lenses.tabs[&tab_id].slide_index, 3);

        // 切回左栏与中栏，验证三栏各自独立保留「文稿」「导图」「演示」状态互不污染。
        assert!(app.focus_workspace_pane(pane_doc));
        assert_eq!(app.active_doc_lens(), DocLens::Manuscript);
        assert!(app.focus_workspace_pane(pane_map));
        assert_eq!(app.active_doc_lens(), DocLens::MindMap);
        assert!(app.focus_workspace_pane(pane_deck));
        assert_eq!(app.active_doc_lens(), DocLens::Presentation);
    });
}
