use super::*;

mod replay;

#[test]
fn wallpaper_bitmap_brush_maps_the_full_bitmap_to_its_cover_rect() {
    let image_rect = Rect::new(-20.0, 10.0, 380.0, 310.0);
    let transform = wallpaper_brush_transform(image_rect, 800.0, 600.0).unwrap();
    assert_eq!(transform.M11, 0.5);
    assert_eq!(transform.M22, 0.5);
    assert_eq!(transform.M31, -20.0);
    assert_eq!(transform.M32, 10.0);
    assert!(wallpaper_brush_transform(image_rect, 0.0, 600.0).is_none());
}

#[test]
fn snapshot_target_dpi_controls_the_dip_viewport_and_can_be_updated() {
    // SAFETY: 为当前测试线程初始化 STA COM 套间。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(400, 300, 144.0).unwrap();
    let mut dpi_x = 0.0;
    let mut dpi_y = 0.0;
    let target = renderer.target.as_ref().unwrap();
    // SAFETY: `target` 在当前测试线程有效，读取目标 DPI 到栈上变量。
    unsafe {
        target.GetDpi(&mut dpi_x, &mut dpi_y);
    }
    assert!((dpi_x - 144.0).abs() < 0.01);
    assert!((dpi_y - 144.0).abs() < 0.01);
    let viewport = renderer.viewport();
    assert!((viewport.width() - 400.0 * 96.0 / 144.0).abs() < 0.01);
    assert!((viewport.height() - 300.0 * 96.0 / 144.0).abs() < 0.01);

    renderer.set_window_dpi(192, 192);
    let viewport = renderer.viewport();
    assert!((viewport.width() - 200.0).abs() < 0.01);
    assert!((viewport.height() - 150.0).abs() < 0.01);
}

#[test]
fn webp_fixtures_decode_to_direct2d_bitmaps() {
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(160, 120, 96.0).unwrap();
    let wic = renderer.wic.as_ref().unwrap();
    let target = renderer.target.as_ref().unwrap();
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    // Synthetic RGB lossy and RGBA lossless fixtures cover both WebP codecs.
    for filename in ["decode-webp-first.webp", "decode-webp-second.webp"] {
        let path = assets.join(filename);
        let source = decode_webp_source(wic, path.to_str().unwrap()).unwrap();
        // SAFETY: The decoded source and converter belong to the same render thread.
        unsafe {
            let converter = wic.CreateFormatConverter().unwrap();
            converter
                .Initialize(
                    &source,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )
                .unwrap();
            let bitmap = target.CreateBitmapFromWicBitmap(&converter, None).unwrap();
            let size = bitmap.GetPixelSize();
            assert_eq!((size.width, size.height), (1600, 900));
        }
    }
}

#[test]
fn svg_logo_decodes_via_direct2d() {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(160, 120, 96.0).unwrap();
    let wic = renderer.wic.as_ref().unwrap();
    let target = renderer.target.as_ref().unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../public/logo.svg");
    let bitmap = decode_bitmap(&renderer.d2d, wic, target, path.to_str().unwrap()).unwrap();
    // SAFETY: `bitmap` 属于当前测试渲染目标。
    let size = unsafe { bitmap.GetPixelSize() };
    assert_eq!((size.width, size.height), (512, 512));
}

#[test]
fn ai_thumbnail_decodes_to_display_pixels_without_rewriting_original() {
    // SAFETY: 为当前测试线程初始化 STA COM 套间。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let path_dir = tempfile::tempdir().unwrap();
    let path = path_dir.path().join("fixture.png");
    let mut renderer = Renderer::new().unwrap();
    let source = renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
    let mut art = DrawList::new();
    art.rect(Rect::from_size(0.0, 0.0, 1200.0, 800.0), 0x335a78);
    renderer.present(HWND::default(), 0xffffff, &art).unwrap();
    renderer.save_snapshot(&source, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let _target = renderer.prepare_snapshot(400, 300, 96.0).unwrap();
    let mut preview = DrawList::new();
    preview.image_thumbnail(
        Rect::from_size(0.0, 0.0, 80.0, 60.0),
        path.to_string_lossy(),
        "preview",
    );
    renderer
        .present(HWND::default(), 0xffffff, &preview)
        .unwrap();
    let thumbnail = thumbnail_key(path.to_str().unwrap(), 80);
    let bitmap = renderer.bitmaps[&thumbnail].as_ref().unwrap();
    // SAFETY: `bitmap` 为当前测试渲染器缓存的有效 `ID2D1Bitmap`。
    let size = unsafe { bitmap.GetPixelSize() };
    assert!(size.width <= 80 && size.height <= 80);
    assert!(size.width > 0 && size.height > 0);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let mut full = DrawList::new();
    full.image(
        Rect::from_size(0.0, 0.0, 400.0, 300.0),
        path.to_string_lossy(),
        "full",
    );
    renderer.present(HWND::default(), 0xffffff, &full).unwrap();
    // SAFETY: 缓存中的全尺寸 `ID2D1Bitmap` 在当前线程有效。
    let size = unsafe {
        renderer
            .bitmaps
            .get(path.to_str().unwrap())
            .unwrap()
            .as_ref()
            .unwrap()
            .GetPixelSize()
    };
    assert_eq!((size.width, size.height), (1200, 800));
    drop(renderer);
}
#[test]
fn offscreen_math_skips_new_resources_and_retains_recent_bitmaps() {
    // SAFETY: 为当前测试线程初始化 STA COM 套间。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(400, 300, 96.0).unwrap();
    renderer.register_bytes(
        "mem://visibility-test",
        crate::ui::math_layout::png("z", 16.0, 0, 2.0).unwrap(),
    );
    let mut list = DrawList::new();
    list.push_clip(Rect::from_size(0.0, 0.0, 400.0, 80.0));
    list.math(Rect::from_size(0.0, 10.0, 30.0, 25.0), "x", 16.0, 0);
    for i in 0..100 {
        list.math(
            Rect::from_size(0.0, 100.0 + i as f32 * 30.0, 80.0, 25.0),
            &format!("x_{{{i}}}"),
            16.0,
            0,
        );
    }
    list.image(
        Rect::from_size(0.0, 200.0, 30.0, 30.0),
        "mem://visibility-test",
        "",
    );
    list.pop_clip();
    renderer.present(HWND::default(), 0xffffff, &list).unwrap();
    assert_eq!(renderer.bitmaps.len(), 1);
    assert!(renderer.bitmaps.values().all(Option::is_some));
    assert!(!renderer.bitmaps.contains_key("mem://visibility-test"));
    let first_key = renderer.bitmaps.keys().next().unwrap().clone();
    let mut next = DrawList::new();
    next.math(Rect::from_size(0.0, 10.0, 80.0, 25.0), "x_{99}", 16.0, 0);
    renderer.present(HWND::default(), 0xffffff, &next).unwrap();
    assert_eq!(renderer.bitmaps.len(), 2);
    assert!(renderer.bitmaps.contains_key(&first_key));
    assert!(renderer.bitmaps.keys().any(|key| key.ends_with("/x_{99}")));
    let mut image = DrawList::new();
    image.image(
        Rect::from_size(0.0, 0.0, 30.0, 30.0),
        "mem://visibility-test",
        "",
    );
    renderer.present(HWND::default(), 0xffffff, &image).unwrap();
    assert_eq!(renderer.bitmaps.len(), 3);
    assert!(renderer.bitmaps["mem://visibility-test"].is_some());
    renderer
        .present(HWND::default(), 0xffffff, &DrawList::new())
        .unwrap();
    assert_eq!(renderer.bitmaps.len(), 3);
}

#[test]
fn exported_pdf_is_readable_by_windows_pdf_engine() {
    let path_dir = tempfile::tempdir().unwrap();
    let path = path_dir.path().join("fixture.pdf");
    export_pdf("# 导出测试\n\n中文 **正文** 与 $x^2$。", &path, None).unwrap();
    let (handle, rx) = crate::pdf::open(path.clone(), path.clone(), 0);
    match rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap() {
        crate::pdf::PdfEvent::Loaded { sizes, .. } => assert_eq!(sizes.len(), 1),
        other => panic!("PDF 打开失败：{other:?}"),
    }
    drop(handle);
    drop(rx);
}

#[test]
fn rgb_unpacks_a_hex_color_channel_by_channel() {
    let c = rgb(0x3C5A78);
    assert!((c.r - 0x3C as f32 / 255.0).abs() < 1e-6);
    assert!((c.g - 0x5A as f32 / 255.0).abs() < 1e-6);
    assert!((c.b - 0x78 as f32 / 255.0).abs() < 1e-6);
    assert_eq!(c.a, 1.0, "颜色令牌不带 alpha，回放时一律不透明");
}

#[test]
fn gpu_mode_is_default() {
    let set = |name| std::env::var_os(name).is_some();
    let software_env = !(set("INKCOVE_GPU") || set("MOCHI_GPU"))
        && (set("INKCOVE_SOFTWARE_RENDER")
            || set("MOCHI_SOFTWARE_RENDER")
            || set("INKCOVE_LOW_MEMORY")
            || set("MOCHI_LOW_MEMORY"));
    assert_eq!(low_memory_mode(), software_env);
}

#[test]
fn snapshot_owns_com_after_its_creating_renderer_returns() {
    std::thread::spawn(|| {
        let snapshot = {
            let mut renderer = Renderer::new().unwrap();
            renderer.prepare_snapshot(2, 2, 96.0).unwrap()
        };
        assert_eq!(
            mochi_platform::com::ComGuard::mta().err().unwrap().code(),
            windows::Win32::Foundation::RPC_E_CHANGED_MODE,
        );
        drop(snapshot);
        let _mta = mochi_platform::com::ComGuard::mta().unwrap();
    })
    .join()
    .unwrap();
}

#[test]
fn renderer_retains_existing_mta_until_its_interfaces_drop() {
    std::thread::spawn(|| {
        let mta = mochi_platform::com::ComGuard::mta().unwrap();
        let renderer = Renderer::new().unwrap();
        drop(mta);
        assert_eq!(
            mochi_platform::com::ComGuard::sta().err().unwrap().code(),
            windows::Win32::Foundation::RPC_E_CHANGED_MODE,
        );
        drop(renderer);
        let _sta = mochi_platform::com::ComGuard::sta().unwrap();
    })
    .join()
    .unwrap();
}

#[path = "compatibility_visual_tests.rs"]
mod compatibility_visual_tests;
