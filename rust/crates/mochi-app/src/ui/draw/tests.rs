use super::*;

#[test]
fn desktop_scaled_text_preserves_grid_alignment() {
    let mut list = DrawList::new();
    list.text_aligned(
        Rect::from_size(0.0, 0.0, 160.0, 40.0),
        "工作台",
        TextStyle::Body16,
        0,
        Align::Center,
    );
    list.scale_text_since(0, 1.5);
    assert!(matches!(
        list.cmds()[0],
        DrawCmd::ScaledText {
            align: Align::Center,
            ..
        }
    ));
}

#[test]
fn only_topmost_caret_blinks_and_modal_without_input_clears_it() {
    let mut list = DrawList::new();
    list.caret(Rect::from_size(1.0, 1.0, 1.0, 20.0), 0);
    let clip = Rect::from_size(20.0, 20.0, 100.0, 20.0);
    list.push_clip(clip);
    list.caret(Rect::from_size(30.0, 10.0, 1.0, 40.0), 0);
    list.pop_clip();
    let caret = Rect::from_size(30.0, 20.0, 1.0, 20.0);
    assert_eq!(list.caret_rect(), Some(caret));
    list.set_caret_visible(true);
    assert_eq!(
        list.cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::Caret { visible: true, .. }))
            .count(),
        1
    );
    list.set_caret_visible(false);
    assert_eq!(list.caret_rect(), Some(caret));
    assert!(list
        .cmds()
        .iter()
        .all(|c| !matches!(c, DrawCmd::Caret { visible: true, .. })));
    list.clear_carets();
    assert_eq!(list.caret_rect(), None);
    assert!(list.finish().is_ok());
}

#[test]
fn a_zero_sized_rect_produces_no_command() {
    let mut list = DrawList::new();
    list.rect(Rect::new(10.0, 10.0, 10.0, 50.0), 0xFF0000);
    list.rect(Rect::new(10.0, 10.0, 50.0, 10.0), 0xFF0000);
    assert!(list.is_empty());
}

#[test]
fn empty_text_produces_no_command() {
    let mut list = DrawList::new();
    list.text(
        Rect::new(0.0, 0.0, 100.0, 20.0),
        "",
        TextStyle::Body,
        0x000000,
    );
    assert!(list.is_empty());
}

#[test]
fn font_text_records_explicit_family_and_skips_empty_inputs() {
    let mut list = DrawList::new();
    list.font_text(
        Rect::new(0.0, 0.0, 120.0, 24.0),
        "",
        "Consolas",
        14.0,
        0x111111,
        Align::Leading,
    );
    assert!(list.is_empty());
    list.font_text(
        Rect::new(0.0, 0.0, 120.0, 24.0),
        "Consolas",
        "Consolas",
        14.0,
        0x111111,
        Align::Leading,
    );
    assert_eq!(list.cmds().len(), 1);
    assert!(matches!(
        &list.cmds()[0],
        DrawCmd::FontText { text, family, .. } if text == "Consolas" && family == "Consolas"
    ));
}

#[test]
fn spinner_frames_change_the_drawn_alpha_sequence() {
    let rect = Rect::from_size(0.0, 0.0, 20.0, 20.0);
    let mut first = DrawList::new();
    first.spinner(rect, 0, 0x123456);
    let mut next = DrawList::new();
    next.spinner(rect, 1, 0x123456);
    assert_ne!(first.cmds(), next.cmds());
    assert_eq!(first.cmds().len(), 8);
    assert!(first.finish().is_ok() && next.finish().is_ok());
}

#[test]
fn resource_visibility_intersects_viewport_and_all_parent_clips() {
    let mut list = DrawList::new();
    let viewport = Rect::from_size(0.0, 0.0, 100.0, 100.0);
    list.push_clip(Rect::from_size(0.0, 0.0, 50.0, 50.0));
    list.math(Rect::from_size(10.0, 10.0, 20.0, 20.0), "visible", 16.0, 0);
    list.push_clip(Rect::from_size(70.0, 0.0, 30.0, 30.0));
    list.image(viewport, "hidden.png", "");
    list.pop_clip();
    list.math(Rect::from_size(60.0, 10.0, 20.0, 20.0), "right", 16.0, 0);
    list.pop_clip();
    list.image(Rect::from_size(0.0, 150.0, 50.0, 50.0), "below.png", "");
    let resources = list.visible_resources(viewport);
    assert_eq!(resources.len(), 1);
    assert!(matches!(&list.cmds()[resources[0]], DrawCmd::Math { tex, .. } if tex == "visible"));
    assert!(list.finish().is_ok());
}

#[test]
fn rotated_images_use_rotated_bounds_and_partial_pixels_are_kept() {
    let mut list = DrawList::new();
    let viewport = Rect::from_size(0.0, 0.0, 100.0, 100.0);
    list.image_rotated(
        Rect::from_size(120.0, 0.0, 20.0, 100.0),
        "rotated.png",
        "",
        90,
    );
    list.math(Rect::from_size(99.5, 20.0, 30.0, 20.0), "partial", 16.0, 0);
    list.math(
        Rect::from_size(100.0, 20.0, 30.0, 20.0),
        "touching",
        16.0,
        0,
    );
    assert_eq!(list.visible_resources(viewport), vec![0, 1]);
}

#[test]
fn a_separator_is_exactly_one_pixel_thick() {
    let mut list = DrawList::new();
    list.hline(0.0, 100.0, 32.0, 0xE7E8EA);
    list.vline(260.0, 0.0, 600.0, 0xE7E8EA);

    assert_eq!(
        list.cmds()[0],
        DrawCmd::Rect {
            rect: Rect::new(0.0, 32.0, 100.0, 33.0),
            color: 0xE7E8EA
        }
    );
    assert_eq!(
        list.cmds()[1],
        DrawCmd::Rect {
            rect: Rect::new(260.0, 0.0, 261.0, 600.0),
            color: 0xE7E8EA
        }
    );
}

#[test]
fn borders_land_inside_the_rect_not_outside_it() {
    // CSS 的 border-b 画在盒子内侧（box-sizing: border-box），
    // 画到外面会盖住下一个面板的第一行像素
    let mut list = DrawList::new();
    let r = Rect::new(0.0, 0.0, 100.0, 32.0);
    list.border_bottom(r, 0x111111);
    list.border_right(r, 0x111111);

    assert_eq!(
        list.cmds()[0],
        DrawCmd::Rect {
            rect: Rect::new(0.0, 31.0, 100.0, 32.0),
            color: 0x111111
        }
    );
    assert_eq!(
        list.cmds()[1],
        DrawCmd::Rect {
            rect: Rect::new(99.0, 0.0, 100.0, 32.0),
            color: 0x111111
        }
    );
}

#[test]
fn a_nested_clip_intersects_with_its_parent_instead_of_replacing_it() {
    let mut list = DrawList::new();
    list.push_clip(Rect::new(0.0, 0.0, 100.0, 100.0));
    list.push_clip(Rect::new(50.0, 50.0, 300.0, 300.0));

    // 内层请求 50..300 且外层限定到 100，实际生效区域为两者的交集
    assert_eq!(list.clip_rect(), Some(Rect::new(50.0, 50.0, 100.0, 100.0)));
    assert_eq!(
        list.cmds()[1],
        DrawCmd::PushClip {
            rect: Rect::new(50.0, 50.0, 100.0, 100.0)
        }
    );
}

#[test]
fn popping_restores_the_parent_clip() {
    let mut list = DrawList::new();
    let outer = Rect::new(0.0, 0.0, 100.0, 100.0);
    list.push_clip(outer);
    list.push_clip(Rect::new(10.0, 10.0, 20.0, 20.0));
    list.pop_clip();
    assert_eq!(list.clip_rect(), Some(outer));
    list.pop_clip();
    assert_eq!(list.clip_rect(), None);
}

#[test]
fn an_extra_pop_is_ignored_rather_than_panicking() {
    // 多弹一次属于调用方错误，为避免绘制阶段 panic 导致整个窗口崩溃，
    // 此处静默忽略多余弹出，裁剪栈配平检查统一交由 finish() 报错
    let mut list = DrawList::new();
    list.pop_clip();
    assert!(list.is_empty());
    assert!(list.finish().is_ok());
}

#[test]
fn finish_rejects_a_clip_that_was_never_popped() {
    let mut list = DrawList::new();
    list.push_clip(Rect::new(0.0, 0.0, 10.0, 10.0));
    assert_eq!(list.finish(), Err(UnbalancedClip { depth: 1 }));

    list.pop_clip();
    assert!(list.finish().is_ok());
}

#[test]
fn clear_resets_the_clip_stack_too() {
    // 上一帧漏了 pop 时，下一帧不该继承那个残留的裁剪区
    let mut list = DrawList::new();
    list.push_clip(Rect::new(0.0, 0.0, 10.0, 10.0));
    list.clear();
    assert_eq!(list.clip_rect(), None);
    assert!(list.finish().is_ok());
}
