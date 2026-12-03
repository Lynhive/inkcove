use super::*;
use crate::ui::interactive::Scene;

fn document_frame(color: u32) -> DrawList {
    let mut list = DrawList::new();
    list.text_aligned(
        Rect::new(2.0, 3.0, 180.0, 31.0),
        "缩放文档 1.25×",
        TextStyle::Label,
        color,
        Align::Center,
    );
    list.scale_text_since(0, 1.25);
    list.text_run(
        Rect::new(2.0, 32.0, 180.0, 59.0),
        "正文 ffi 👩‍💻",
        TextStyle::Body,
        color,
        Align::Leading,
        Emphasis::Bold,
    );
    list.font_text(
        Rect::new(2.0, 61.0, 180.0, 85.0),
        "Segoe UI",
        "Segoe UI",
        16.0,
        color,
        Align::Trailing,
    );
    list.math(
        Rect::new(3.0, 91.0, 80.0, 126.0),
        r"\frac{x}{2}",
        18.0,
        color,
    );
    let mut scene = Scene::default();
    scene.apply(
        false,
        &[serde_json::json!(["t", "Canvas", 6, 23, 17, "#3189ad", 1])],
    );
    list.canvas(
        Rect::new(100.0, 92.0, 180.0, 124.0),
        (80.0, 32.0),
        std::sync::Arc::new(scene),
        None,
        0xffffff,
    );
    list.cubic_bezier(
        (3.0, 145.0),
        (46.0, 125.0),
        (90.0, 158.0),
        (175.0, 134.0),
        color,
        2.0,
    );
    list.rect_alpha(Rect::new(1.0, 153.0, 180.0, 157.0), color, 0.35);
    list
}

fn pixels(snapshot: &Snapshot, width: u32, height: u32) -> Vec<u8> {
    let mut data = vec![0; (width * height * 4) as usize];
    // SAFETY: EndDraw completed and the buffer covers every row of the WIC bitmap.
    unsafe {
        snapshot
            .bitmap
            .CopyPixels(std::ptr::null(), width * 4, &mut data)
    }
    .unwrap();
    data
}

// Run with cargo test -p mochi-app benchmark_directwrite_frame -- --ignored --nocapture
#[test]
#[ignore = "measures real Direct2D draw sessions on a software target"]
fn benchmark_directwrite_frame() {
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
    const FRAMES: u32 = 150;
    let mut renderer = Renderer::new().unwrap();
    let snapshot = renderer.prepare_snapshot(520, 720, 96.0).unwrap();
    let mut list = DrawList::new();
    for row in 0..30 {
        list.text(
            Rect::from_size(4.0, row as f32 * 24.0, 505.0, 24.0),
            format!("第 {row} 行  ·  office / 文档与公式  ·  📝"),
            TextStyle::Body,
            0x143045,
        );
    }
    let target = renderer.target.as_ref().unwrap().clone();
    let format = renderer
        .formats
        .get(&(TextStyle::Body, Align::Leading, Emphasis::None))
        .unwrap();
    let brush = renderer.brushes.as_mut().unwrap().get(0x143045).unwrap();
    let direct = || {
        // SAFETY: local WIC render target and brush share a resource domain. All UTF-16
        // buffers and the format outlive their synchronous DrawText calls.
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&rgb(0xffffff)));
            for cmd in list.cmds() {
                let DrawCmd::Text { rect, text, .. } = cmd else {
                    unreachable!()
                };
                let utf16: Vec<_> = text.encode_utf16().collect();
                target.DrawText(
                    &utf16,
                    &format,
                    &d2d_rect(rect),
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    Default::default(),
                );
            }
            target.EndDraw(None, None).unwrap();
        }
    };
    direct();
    let reference = pixels(&snapshot, 520, 720);
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert!(
        reference == pixels(&snapshot, 520, 720),
        "cached layout differs from DrawText"
    );
    let mut direct_time = Duration::ZERO;
    let mut cached_time = Duration::ZERO;
    for i in 0..FRAMES {
        // Alternate order so warm instruction caches or thermal changes affect both paths.
        for direct_first in [true, false] {
            let start = Instant::now();
            if (i % 2 == 0) == direct_first {
                direct();
                direct_time += start.elapsed();
            } else {
                renderer.render_snapshot(0xffffff, &list).unwrap();
                cached_time += start.elapsed();
            }
        }
    }
    eprintln!(
        "30 rows, {FRAMES} WIC frames per path: DrawText {:?}/frame, cached replay {:?}/frame",
        direct_time / FRAMES,
        cached_time / FRAMES
    );
}

#[test]
fn warm_replay_matches_recreated_target_across_dpi_and_palette_changes() {
    let mut renderer = Renderer::new().unwrap();
    for (dpi, foreground, background) in [(96.0, 0x102030, 0xffffff), (144.0, 0xe0e4ea, 0x20242a)] {
        let list = document_frame(foreground);
        let width = (192.0 * dpi / 96.0) as u32;
        let height = (160.0 * dpi / 96.0) as u32;
        let snapshot = renderer.prepare_snapshot(width, height, dpi).unwrap();
        renderer.render_snapshot(background, &list).unwrap();
        let first = pixels(&snapshot, width, height);
        let background_pixel = &first[..4];
        for (top, bottom, left, right) in [
            (3, 31, 2, 180),
            (32, 59, 2, 180),
            (61, 85, 2, 180),
            (91, 126, 3, 80),
            (92, 124, 100, 180),
            (125, 152, 2, 178),
            (153, 157, 2, 178),
        ] {
            let px = |dip| (dip as f32 * dpi / 96.0) as usize;
            assert!(
                (px(top)..px(bottom)).any(|y| (px(left)..px(right)).any(|x| {
                    let offset = 4 * (y * width as usize + x);
                    &first[offset..offset + 4] != background_pixel
                })),
                "empty command region at ({left}, {top}), {dpi} DPI"
            );
        }
        renderer.render_snapshot(background, &list).unwrap();
        assert!(
            first == pixels(&snapshot, width, height),
            "warm replay changed pixels"
        );
        let replacement = renderer.prepare_snapshot(width, height, dpi).unwrap();
        renderer.render_snapshot(background, &list).unwrap();
        assert!(
            first == pixels(&replacement, width, height),
            "replacement target changed pixels"
        );
    }
}
