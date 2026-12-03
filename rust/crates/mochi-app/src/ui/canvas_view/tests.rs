use super::*;

const BODY: Rect = Rect {
    left: 100.0,
    top: 80.0,
    right: 900.0,
    bottom: 680.0,
};
fn state() -> State {
    State::parse(r#"{"version":1,"cards":[]}"#).unwrap()
}
fn draw(state: &mut State) {
    state.set_tool(Tool::Pen);
    state.pointer_down(BODY, 180.0, 180.0, false);
    state.pointer_move(BODY, 240.0, 220.0);
    state.release();
}

#[test]
fn canvas_ai_edit_preserves_user_work_and_rejects_active_gestures() {
    let mut s = state();
    draw(&mut s);
    let before = s.document.clone();
    let revision = mochi_core::canvas::drawing::revision(&before);
    let args = serde_json::json!({"expectedRevision":revision,"drawing":{"texts":[{"text":"第一行\n第二行\n第三行","x":200,"y":200,"width":200,"fontSize":24}]}});
    s.pointer_down(BODY, 400.0, 200.0, false);
    assert!(s.apply_ai_edit("canvas_draw", &args).is_err());
    s.release();
    assert!(s.apply_ai_edit("canvas_draw", &args).is_err()); // 手动绘制后，旧请求已过期
    assert!(s.undo_redo(false));
    s.apply_ai_edit("canvas_draw", &args).unwrap();
    assert_eq!(s.document.strokes, before.strokes);
    assert!(s.document.texts[0].height > 90.0);
    assert_eq!(s.undo.len(), 2); // 原有的手动绘制 + 一批 AI 操作
    assert!(s.undo_redo(false));
    assert_eq!(s.document, before);
}

#[test]
fn zoom_keeps_the_pointer_world_position_stable() {
    let mut s = state();
    s.document.viewport.x = -500.0;
    s.document.viewport.y = 200.0;
    let before = s.world(BODY, 420.0, 300.0);
    assert!(s.zoom_at(BODY, 420.0, 300.0, 1.2));
    let after = s.world(BODY, 420.0, 300.0);
    assert!((before.x - after.x).abs() < 0.001 && (before.y - after.y).abs() < 0.001);
    assert!(!s.zoom_at(BODY, 420.0, 300.0, f64::NAN));
}

#[test]
fn ink_uses_world_coordinates_and_survives_save_reload() {
    let mut s = state();
    s.document.viewport.x = -500.0;
    s.document.viewport.zoom = 2.0;
    draw(&mut s);
    assert_eq!(
        s.document.strokes[0].points[0],
        Point { x: -460.0, y: 50.0 }
    );
    assert_eq!(
        State::parse(&s.serialized().unwrap()).unwrap().document,
        s.document
    );
}

#[test]
fn tap_is_a_visible_stroke_and_cancel_does_not_save_draft() {
    let mut s = state();
    s.set_tool(Tool::Pen);
    s.pointer_down(BODY, 180.0, 180.0, false);
    s.release();
    assert_eq!(s.document.strokes[0].points.len(), 1);
    s.pointer_down(BODY, 220.0, 220.0, false);
    s.cancel_gesture();
    assert_eq!(s.document.strokes.len(), 1);
}

#[test]
fn eraser_is_one_undoable_gesture_and_does_not_erase_text() {
    let mut s = state();
    draw(&mut s);
    s.create_text(Point { x: 80.0, y: 100.0 });
    s.editor.as_mut().unwrap().field.buffer.insert("保留文字");
    s.finish_editing();
    s.set_tool(Tool::Eraser);
    s.pointer_down(BODY, 160.0, 180.0, false);
    s.pointer_move(BODY, 260.0, 220.0);
    s.release();
    assert!(s.document.strokes.is_empty());
    assert_eq!(s.document.texts.len(), 1);
    assert!(s.undo_redo(false));
    assert_eq!(s.document.strokes.len(), 1);
    assert!(s.undo_redo(true));
    assert!(s.document.strokes.is_empty());
}

#[test]
fn text_supports_chinese_ime_multiline_and_whole_note_undo() {
    let mut s = state();
    s.create_text(Point {
        x: -3000.0,
        y: 2000.0,
    });
    s.editor
        .as_mut()
        .unwrap()
        .field
        .buffer
        .set_composition("中文", 2);
    s.sync_text();
    assert_eq!(s.document.texts[0].text, "");
    s.editor
        .as_mut()
        .unwrap()
        .field
        .buffer
        .commit_composition("中文😀");
    s.sync_text();
    s.text_key(13, false, false);
    s.editor.as_mut().unwrap().field.buffer.insert("第二行");
    s.finish_editing();
    assert_eq!(s.document.texts[0].text, "中文😀\n第二行");
    assert!(s.undo_redo(false));
    assert!(s.document.texts.is_empty());
    assert!(s.undo_redo(true));
    assert_eq!(s.document.texts.len(), 1);
}

#[test]
fn empty_text_is_discarded_without_an_undo_entry() {
    let mut s = state();
    s.create_text(Point { x: 1.0, y: 2.0 });
    s.finish_editing();
    assert!(s.document.texts.is_empty());
    assert!(!s.undo_redo(false));
}

#[test]
fn moving_a_stroke_can_be_undone_without_resetting_viewport() {
    let mut s = state();
    draw(&mut s);
    let original = s.document.strokes[0].clone();
    s.set_tool(Tool::Select);
    s.pointer_down(BODY, 180.0, 180.0, false);
    assert_eq!(s.selected, Some(Element::Stroke(0)));
    s.pointer_move(BODY, 200.0, 210.0);
    s.release();
    assert_ne!(s.document.strokes[0], original);
    s.document.viewport.x = 999.0;
    s.undo_redo(false);
    assert_eq!(s.document.strokes[0], original);
    assert_eq!(s.document.viewport.x, 999.0);
}

#[test]
fn fit_frames_text_strokes_and_references_including_negative_coordinates() {
    let mut s = state();
    draw(&mut s);
    s.add_references(["inkcove://open?path=notes%2Fa.md&kind=file&label=A".into()])
        .unwrap();
    s.create_text(Point {
        x: -3200.0,
        y: 1700.0,
    });
    s.editor.as_mut().unwrap().field.buffer.insert("远处的笔记");
    s.finish_editing();
    s.fit_to_content(BODY);
    let rect = s.screen_rect(BODY, s.document.bounds().unwrap());
    assert!(
        rect.left >= BODY.left
            && rect.top >= BODY.top
            && rect.right <= BODY.right
            && rect.bottom <= BODY.bottom
    );
}

#[test]
fn toolbar_hit_regions_do_not_overlap_surface_on_narrow_windows() {
    for width in [260.0, 420.0, 900.0] {
        let mut s = state();
        s.create_text(Point {
            x: -300.0,
            y: -500.0,
        });
        let area = Rect::from_size(0.0, 0.0, width, 600.0);
        let l = layout(&s, area);
        for (rect, hit) in &l.entries {
            if *hit != Hit::Surface && *hit != Hit::Resize {
                assert!(
                    area.left <= rect.left
                        && rect.right <= area.right
                        && area.top <= rect.top
                        && rect.bottom <= area.bottom,
                    "toolbar control should stay in its viewport: {hit:?}"
                );
                assert!(rect.intersect(&l.body).is_empty(), "{hit:?}");
                assert_eq!(
                    l.hit(
                        (rect.left + rect.right) / 2.0,
                        (rect.top + rect.bottom) / 2.0
                    ),
                    Some(*hit),
                    "toolbar control should hit the same region it paints: {hit:?}"
                );
            }
        }
        for hit in [
            Hit::Tool(Tool::Select),
            Hit::Tool(Tool::Frame),
            Hit::Tool(Tool::Connector),
            Hit::Tool(Tool::Pen),
            Hit::Tool(Tool::Text),
            Hit::Tool(Tool::Eraser),
            Hit::Tool(Tool::Hand),
            Hit::AddReference,
            Hit::Undo,
            Hit::Redo,
            Hit::Delete,
            Hit::Grid,
            Hit::FitContent,
            Hit::ZoomIn,
            Hit::ResetZoom,
            Hit::ZoomOut,
        ] {
            assert!(l.entries.iter().any(|(_, candidate)| *candidate == hit));
        }
        assert_eq!(
            l.entries
                .iter()
                .filter(|(_, hit)| matches!(hit, Hit::Color(_)))
                .count(),
            COLORS.len()
        );
        assert_eq!(
            l.entries
                .iter()
                .filter(|(_, hit)| matches!(hit, Hit::FontSize(_)))
                .count(),
            FONT_SIZES.len()
        );
        let ink_layout = layout(&state(), area);
        assert_eq!(
            ink_layout
                .entries
                .iter()
                .filter(|(_, hit)| matches!(hit, Hit::Width(_)))
                .count(),
            WIDTHS.len()
        );
    }
}

#[test]
fn canvas_body_and_toolbar_surfaces_are_painted_once_without_overlap() {
    let s = state();
    let area = Rect::from_size(0.0, 0.0, 900.0, 600.0);
    let l = layout(&s, area);
    let header = Rect::new(area.left, area.top, area.right, l.body.top);
    let footer = Rect::new(area.left, l.body.bottom, area.right, area.bottom);
    let mut list = crate::ui::draw::DrawList::new();

    paint(
        &mut list,
        area,
        &s,
        &l,
        None,
        crate::ui::theme::tokens().palette(false),
    );

    let full_surfaces: Vec<_> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            crate::ui::draw::DrawCmd::Surface { rect, radius, .. } if *radius == 0.0 => Some(*rect),
            _ => None,
        })
        .collect();
    assert!(full_surfaces.contains(&l.body));
    assert!(full_surfaces.contains(&header));
    assert!(full_surfaces.contains(&footer));
    assert!(!full_surfaces.contains(&area));
    assert!(l.body.intersect(&header).is_empty());
    assert!(l.body.intersect(&footer).is_empty());
    assert!(header.intersect(&footer).is_empty());
}

#[test]
fn invalid_reference_batch_is_atomic() {
    let mut s = state();
    assert!(s
        .add_references([
            "inkcove://open?path=a.md&kind=file".into(),
            "invalid".into()
        ])
        .is_err());
    assert!(s.document.cards.is_empty());
}

#[test]
fn styling_text_keeps_editing_and_resizing_reflows_without_losing_content() {
    let mut s = state();
    s.create_text(Point { x: 100.0, y: 100.0 });
    s.editor
        .as_mut()
        .unwrap()
        .field
        .buffer
        .insert("这是一段需要自动换行的中文自由笔记。".repeat(5).as_str());
    s.sync_text();
    s.apply_style(Hit::Color(2));
    s.apply_style(Hit::FontSize(2));
    assert!(s.editor.is_some());
    assert_eq!(s.document.texts[0].color, COLORS[2]);
    assert_eq!(s.document.texts[0].font_size, FONT_SIZES[2]);
    let text = s.document.texts[0].text.clone();
    s.finish_editing();
    let height = s.document.texts[0].height;
    s.begin_resize();
    s.pointer_move(BODY, 350.0, 400.0);
    s.release();
    assert!(s.document.texts[0].height > height);
    assert_eq!(s.document.texts[0].text, text);
    s.undo_redo(false);
    assert_eq!(s.document.texts[0].width, 320.0);
}

#[test]
fn marquee_select_shift_toggle_and_batch_move_align_delete() {
    let mut s = state();
    s.add_references([
        "inkcove://open?path=a.md&kind=file&label=A".into(),
        "inkcove://open?path=b.md&kind=file&label=B".into(),
        "inkcove://open?path=c.md&kind=file&label=C".into(),
    ])
    .unwrap();
    s.document.cards[0].x = 40.0;
    s.document.cards[0].y = 50.0;
    s.document.cards[1].x = 320.0;
    s.document.cards[1].y = 160.0;
    s.document.cards[2].x = 640.0;
    s.document.cards[2].y = 320.0;

    // 选择工具在空白处拖拽应执行橡皮筋框选，不平移视口
    s.set_tool(Tool::Select);
    s.pointer_down_with_modifiers(BODY, BODY.left + 10.0, BODY.top + 10.0, false, false);
    s.pointer_move(BODY, BODY.left + 500.0, BODY.top + 280.0);
    s.release();
    assert_eq!(s.document.viewport, Default::default());
    assert_eq!(s.selection, vec![Element::Card(0), Element::Card(1)]);
    assert!(s.can_align());

    // Shift 点击加选与反选
    s.pointer_down_with_modifiers(BODY, BODY.left + 700.0, BODY.top + 360.0, false, true);
    s.release();
    assert_eq!(
        s.selection,
        vec![Element::Card(0), Element::Card(1), Element::Card(2)]
    );
    s.pointer_down_with_modifiers(BODY, BODY.left + 700.0, BODY.top + 360.0, false, true);
    s.release();
    assert_eq!(s.selection, vec![Element::Card(0), Element::Card(1)]);

    // 多选状态下工具栏暴露对齐按钮
    let l = layout(&s, Rect::from_size(0.0, 0.0, 980.0, 620.0));
    assert!(l
        .entries
        .iter()
        .any(|(_, h)| *h == Hit::Align(AlignMode::Left)));
    assert!(l
        .entries
        .iter()
        .any(|(_, h)| *h == Hit::Align(AlignMode::Top)));

    // 批量拖拽移动：点击已选中的卡片不应冲掉多选
    s.pointer_down_with_modifiers(BODY, BODY.left + 100.0, BODY.top + 90.0, false, false);
    s.pointer_move(BODY, BODY.left + 140.0, BODY.top + 120.0);
    s.release();
    assert_eq!((s.document.cards[0].x, s.document.cards[0].y), (80.0, 80.0));
    assert_eq!(
        (s.document.cards[1].x, s.document.cards[1].y),
        (360.0, 190.0)
    );
    assert_eq!(
        (s.document.cards[2].x, s.document.cards[2].y),
        (640.0, 320.0)
    );

    // 批量对齐（顶对齐 + 左对齐）
    assert!(s.align_selected(AlignMode::Top));
    assert_eq!(s.document.cards[1].y, 80.0);
    assert!(s.align_selected(AlignMode::Left));
    assert_eq!(s.document.cards[1].x, 80.0);

    // Space 临时抓手仍保持平移视口
    s.pointer_down_with_modifiers(BODY, BODY.left + 20.0, BODY.top + 20.0, true, false);
    s.pointer_move(BODY, BODY.left + 70.0, BODY.top + 60.0);
    s.release();
    assert_eq!(s.document.viewport.x, -50.0);
    assert_eq!(s.document.viewport.y, -40.0);
    s.reset_view();

    // 批量删除与整组撤销
    s.delete_selected();
    assert_eq!(s.document.cards.len(), 1);
    assert_eq!(s.document.cards[0].x, 640.0);
    assert!(s.undo_redo(false));
    assert_eq!(s.document.cards.len(), 3);
}

#[test]
fn hover_ports_drag_to_connect_and_inline_relationship_label() {
    let mut s = state();
    s.add_references([
        "inkcove://open?path=a.md&kind=file&label=起点".into(),
        "inkcove://open?path=b.md&kind=file&label=终点".into(),
    ])
    .unwrap();
    s.document.cards[0].x = 60.0;
    s.document.cards[0].y = 120.0;
    s.document.cards[0].width = 200.0;
    s.document.cards[0].height = 100.0;
    s.document.cards[1].x = 420.0;
    s.document.cards[1].y = 120.0;
    s.document.cards[1].width = 200.0;
    s.document.cards[1].height = 100.0;
    let id_a = s.document.cards[0].id.clone();
    let id_b = s.document.cards[1].id.clone();

    // 鼠标悬停卡片即浮现四边连接锚点
    assert!(s.pointer_hover(BODY, BODY.left + 160.0, BODY.top + 170.0));
    let ports = s.visible_ports(BODY);
    assert_eq!(ports.len(), 4);
    assert!(ports.iter().all(|p| p.id == id_a));

    // 从右侧锚点一拉即连至目标卡片左侧锚点
    s.pointer_down_with_modifiers(BODY, BODY.left + 260.0, BODY.top + 170.0, false, false);
    s.pointer_move(BODY, BODY.left + 420.0, BODY.top + 170.0);
    s.release();
    assert_eq!(s.document.connectors.len(), 1);
    assert_eq!(
        s.document.connectors[0].from,
        ConnectorEnd::Attached {
            id: id_a,
            side: AnchorSide::Right
        }
    );
    assert_eq!(
        s.document.connectors[0].to,
        ConnectorEnd::Attached {
            id: id_b,
            side: AnchorSide::Left
        }
    );

    // 原位线上写关系词，按 Enter 直接提交单行输入
    s.edit_connector_label(0);
    assert_eq!(
        s.editor.as_ref().map(|e| e.kind),
        Some(EditKind::ConnectorLabel(0))
    );
    s.editor.as_mut().unwrap().field.buffer.insert("推导自");
    s.sync_text();
    assert!(s.text_key(0x0d, false, false));
    assert!(s.editor.is_none());
    assert_eq!(s.document.connectors[0].label, "推导自");

    // 移动目标卡片后连线端点跟随，删除目标卡片自动清理悬空连线
    s.set_single_selection(Some(Element::Card(1)));
    s.pointer_down_with_modifiers(BODY, BODY.left + 500.0, BODY.top + 170.0, false, false);
    s.pointer_move(BODY, BODY.left + 540.0, BODY.top + 210.0);
    s.release();
    let (end_pt, _) = s
        .document
        .resolve_endpoint(&s.document.connectors[0].to)
        .unwrap();
    assert_eq!(end_pt, Point { x: 460.0, y: 210.0 });

    s.set_single_selection(Some(Element::Card(1)));
    s.delete_selected();
    assert!(s.document.connectors.is_empty());
}

#[test]
fn frame_creation_inline_rename_and_child_containment_move() {
    let mut s = state();
    s.add_references([
        "inkcove://open?path=in.md&kind=file&label=框内卡片".into(),
        "inkcove://open?path=out.md&kind=file&label=框外卡片".into(),
    ])
    .unwrap();
    s.document.cards[0].x = 90.0;
    s.document.cards[0].y = 120.0;
    s.document.cards[0].width = 200.0;
    s.document.cards[0].height = 90.0;
    s.document.cards[1].x = 560.0;
    s.document.cards[1].y = 120.0;

    // 拖出分区框后自动切回选择工具并激活标题原位编辑
    s.set_tool(Tool::Frame);
    s.pointer_down_with_modifiers(BODY, BODY.left + 40.0, BODY.top + 40.0, false, false);
    s.pointer_move(BODY, BODY.left + 420.0, BODY.top + 320.0);
    s.release();
    assert_eq!(s.tool, Tool::Select);
    assert_eq!(s.document.frames.len(), 1);
    assert_eq!(
        s.editor.as_ref().map(|e| e.kind),
        Some(EditKind::FrameTitle(0))
    );
    s.editor.as_mut().unwrap().field.buffer.insert("核心概念区");
    s.sync_text();
    assert!(s.text_key(0x0d, false, false));
    assert_eq!(s.document.frames[0].title, "核心概念区");

    // 拖动 Frame 标题栏时自动联动内部卡片，不影响外部卡片
    s.pointer_down_with_modifiers(BODY, BODY.left + 120.0, BODY.top + 54.0, false, false);
    s.pointer_move(BODY, BODY.left + 170.0, BODY.top + 94.0);
    s.release();
    assert_eq!(
        (s.document.frames[0].x, s.document.frames[0].y),
        (90.0, 80.0)
    );
    assert_eq!(
        (s.document.cards[0].x, s.document.cards[0].y),
        (140.0, 160.0)
    );
    assert_eq!(
        (s.document.cards[1].x, s.document.cards[1].y),
        (560.0, 120.0)
    );

    // 同时选中 Frame 与其内部卡片时不会双重位移
    s.set_selection(vec![Element::Frame(0), Element::Card(0)]);
    s.pointer_down_with_modifiers(BODY, BODY.left + 170.0, BODY.top + 94.0, false, false);
    s.pointer_move(BODY, BODY.left + 190.0, BODY.top + 104.0);
    s.release();
    assert_eq!(
        (s.document.frames[0].x, s.document.frames[0].y),
        (110.0, 90.0)
    );
    assert_eq!(
        (s.document.cards[0].x, s.document.cards[0].y),
        (160.0, 170.0)
    );
}

#[test]
fn card_four_corner_resize_and_miniature_note_and_image_preview() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let notes_dir = root.join("notes");
    std::fs::create_dir_all(&notes_dir).unwrap();

    // 构造合法的 4x4 24-bit BMP 供尺寸嗅探与缩略图管线测试
    let mut bmp = vec![0u8; 54 + 48];
    let bmp_len = bmp.len() as u32;
    bmp[0..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&bmp_len.to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&4i32.to_le_bytes());
    bmp[22..26].copy_from_slice(&4i32.to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    let img_file = notes_dir.join("hero.bmp");
    std::fs::write(&img_file, &bmp).unwrap();

    let md_file = notes_dir.join("summary.md");
    std::fs::write(
        &md_file,
        "---\ntags: [canvas]\n---\n# 第一节 核心定理\n![示意图](hero.bmp)\n这里是一段正文摘要说明。\n- [x] 已验证性质\n> 关键引理引用\n",
    )
    .unwrap();

    let mut s = state();
    s.set_context_paths(Some(root.clone()), Some(root.join("board.mcanvas")));
    s.add_references([
        "inkcove://open?path=notes%2Fsummary.md&kind=file&label=核心定理".into(),
        "inkcove://open?path=notes%2Fhero.bmp&kind=file&label=独立图片".into(),
    ])
    .unwrap();
    s.document.cards[0].x = 40.0;
    s.document.cards[0].y = 40.0;
    s.document.cards[0].width = 260.0;
    s.document.cards[0].height = 88.0;
    s.document.cards[1].x = 460.0;
    s.document.cards[1].y = 40.0;
    s.document.cards[1].width = 240.0;
    s.document.cards[1].height = 200.0;

    // 选中引用卡片后四角均可命中缩放手柄
    s.set_single_selection(Some(Element::Card(0)));
    assert_eq!(
        s.resize_corner_at(BODY, BODY.left + 40.0, BODY.top + 40.0)
            .map(|c| c.1),
        Some(ResizeCorner::TopLeft)
    );
    assert_eq!(
        s.resize_corner_at(BODY, BODY.left + 300.0, BODY.top + 40.0)
            .map(|c| c.1),
        Some(ResizeCorner::TopRight)
    );
    assert_eq!(
        s.resize_corner_at(BODY, BODY.left + 40.0, BODY.top + 128.0)
            .map(|c| c.1),
        Some(ResizeCorner::BottomLeft)
    );
    assert_eq!(
        s.resize_corner_at(BODY, BODY.left + 300.0, BODY.top + 128.0)
            .map(|c| c.1),
        Some(ResizeCorner::BottomRight)
    );

    // 拖拽右下角放大卡片至 380x340
    s.pointer_down_with_modifiers(BODY, BODY.left + 300.0, BODY.top + 128.0, false, false);
    s.pointer_move(BODY, BODY.left + 420.0, BODY.top + 380.0);
    s.release();
    assert_eq!(
        (s.document.cards[0].width, s.document.cards[0].height),
        (380.0, 340.0)
    );

    let area = Rect::from_size(0.0, 0.0, 960.0, 680.0);
    let l = layout(&s, area);
    let mut list = crate::ui::draw::DrawList::new();
    paint(
        &mut list,
        area,
        &s,
        &l,
        None,
        crate::ui::theme::tokens().palette(false),
    );

    let texts: Vec<&str> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            crate::ui::draw::DrawCmd::Text { text, .. }
            | crate::ui::draw::DrawCmd::ScaledText { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|t| t.contains("第一节 核心定理")));
    assert!(texts.iter().any(|t| t.contains("这里是一段正文摘要说明")));
    assert!(texts.iter().any(|t| t.contains("已验证性质")));
    assert!(texts.iter().any(|t| t.contains("关键引理引用")));

    let thumbnails = list
        .cmds()
        .iter()
        .filter(|cmd| {
            matches!(
                cmd,
                crate::ui::draw::DrawCmd::Image {
                    thumbnail: true,
                    ..
                }
            )
        })
        .count();
    assert_eq!(thumbnails, 2);

    // 磁盘序列化仅保存引用链接与几何尺寸，绝不冗余拷贝笔记正文
    let raw = s.serialized().unwrap();
    assert!(!raw.contains("这里是一段正文摘要说明"));
    assert!(!raw.contains("已验证性质"));
}
