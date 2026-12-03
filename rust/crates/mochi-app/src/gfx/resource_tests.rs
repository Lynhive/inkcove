use super::*;

fn image_fixture() -> Vec<u8> {
    crate::ui::math_layout::png("x", 16.0, 0x123456, 2.0).unwrap()
}

#[test]
fn solid_and_alpha_brush_caches_have_hard_limits_and_quantize_alpha() {
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    let brushes = renderer.brushes.as_mut().unwrap();
    let first = brushes.get_alpha(0x123456, 0.5).unwrap();
    let same = brushes.get_alpha(0x123456, 0.5001).unwrap();
    assert_eq!(first.as_raw(), same.as_raw());
    assert_eq!(brushes.alpha_cache.len(), 1);
    assert_eq!(alpha_key(f32::NAN), 0);
    assert_eq!(alpha_key(f32::NEG_INFINITY), 0);
    assert_eq!(alpha_key(-1.0), 0);
    assert_eq!(alpha_key(2.0), 255);
    for color in 0..(BRUSH_CACHE_CAPACITY * 2) as u32 {
        assert!(brushes.get(color).is_some());
        assert!(brushes.cache.len() <= BRUSH_CACHE_CAPACITY);
    }
    for color in 0..(ALPHA_BRUSH_CACHE_CAPACITY * 2) as u32 {
        assert!(brushes.get_alpha(color, 0.5).is_some());
        assert!(brushes.alpha_cache.len() <= ALPHA_BRUSH_CACHE_CAPACITY);
    }
}

#[test]
fn rect_and_rounded_rect_alpha_share_the_cached_brush_across_frames() {
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    let mut list = DrawList::new();
    list.rect_alpha(Rect::from_size(0.0, 0.0, 20.0, 20.0), 0x123456, 0.5);
    list.rounded_rect_alpha(
        Rect::from_size(25.0, 0.0, 20.0, 20.0),
        4.0,
        0x123456,
        0.5001,
    );
    renderer.render_snapshot(0xffffff, &list).unwrap();
    let brushes = renderer.brushes.as_mut().unwrap();
    assert_eq!(brushes.alpha_cache.len(), 1);
    let first = brushes.get_alpha(0x123456, 0.5).unwrap();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    let brushes = renderer.brushes.as_mut().unwrap();
    assert_eq!(brushes.alpha_cache.len(), 1);
    assert_eq!(
        first.as_raw(),
        brushes.get_alpha(0x123456, 0.5).unwrap().as_raw()
    );
}

#[test]
fn cubic_bezier_cache_quantizes_coordinates_and_survives_target_reset() {
    let points = [(1.0, 2.0), (10.0, 20.0), (30.0, 40.0), (50.0, 55.0)];
    let key = CubicBezierKey::new(points).unwrap();
    let mut equivalent = points;
    equivalent[0].0 += 0.001;
    assert_eq!(CubicBezierKey::new(equivalent), Some(key));
    equivalent[0].0 += 0.02;
    assert_ne!(CubicBezierKey::new(equivalent), Some(key));
    equivalent[0].0 = f32::NAN;
    assert!(CubicBezierKey::new(equivalent).is_none());

    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    let mut list = DrawList::new();
    list.cubic_bezier(points[0], points[1], points[2], points[3], 0, 1.0);
    renderer.render_snapshot(0xffffff, &list).unwrap();
    let first = renderer.bezier_geometry.get(&key).unwrap().clone();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert_eq!(renderer.bezier_geometry.len(), 1);
    assert_eq!(
        first.as_raw(),
        renderer.bezier_geometry.get(&key).unwrap().as_raw()
    );
    let _replacement = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    assert_eq!(
        first.as_raw(),
        renderer.bezier_geometry.get(&key).unwrap().as_raw()
    );
}

#[test]
fn bitmap_lru_keeps_recent_scrolled_images_and_evicts_the_oldest() {
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    let bytes = image_fixture();
    for key in ["mem://a", "mem://b", "mem://c"] {
        renderer.register_bytes(key, bytes.clone());
    }
    renderer.ensure_bitmap("mem://a");
    let weight = bitmap_bytes(&renderer.bitmaps["mem://a"]);
    assert!(weight > 0);
    assert_eq!(BITMAP_CACHE_BUDGET, 64 * 1024 * 1024);
    let first = renderer.bitmaps.peek("mem://a").unwrap().clone();
    renderer.bitmaps = resource_cache::ResourceCache::new(2, weight * 2);
    renderer.cache_bitmap("mem://a".into(), first);
    renderer.trim_bitmap_cache(&std::collections::HashSet::from(["mem://a".into()]));
    renderer.ensure_bitmap("mem://b");
    renderer.trim_bitmap_cache(&std::collections::HashSet::from(["mem://b".into()]));
    assert!(renderer.bitmaps.contains_key("mem://a"));
    renderer.trim_bitmap_cache(&std::collections::HashSet::from(["mem://a".into()]));
    renderer.ensure_bitmap("mem://c");
    renderer.trim_bitmap_cache(&std::collections::HashSet::from(["mem://c".into()]));
    assert!(renderer.bitmaps.contains_key("mem://a"));
    assert!(renderer.bitmaps.contains_key("mem://c"));
    assert!(!renderer.bitmaps.contains_key("mem://b"));
    assert_eq!(renderer.bitmaps.bytes(), weight * 2);
    assert!(renderer.has_bytes("mem://b"));
    renderer.trim_bitmap_cache(&std::collections::HashSet::new());
    assert_eq!(renderer.bitmaps.len(), 2);
}

#[test]
fn wallpaper_brushes_reuse_across_frames_and_follow_source_and_target_lifetimes() {
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    let bytes = image_fixture();
    renderer.register_bytes("mem://wallpaper", bytes.clone());
    let rect = Rect::from_size(0.0, 0.0, 80.0, 60.0);
    let mut list = DrawList::new();
    list.rounded_surface(rect, 4.0, 0xffffff);
    crate::ui::background::apply(
        &mut list,
        "mem://wallpaper",
        (80, 60),
        rect,
        theme::tokens().palette(false),
    );
    let image_rect = list
        .cmds()
        .iter()
        .find_map(|command| match command {
            DrawCmd::WallpaperSurface { image_rect, .. } => Some(*image_rect),
            _ => None,
        })
        .unwrap();
    let key = wallpaper_brush_key("mem://wallpaper", &image_rect);
    renderer.render_snapshot(0xffffff, &list).unwrap();
    let first = renderer.wallpaper_brushes.get(&key).unwrap().clone();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert_eq!(
        first.as_raw(),
        renderer.wallpaper_brushes.get(&key).unwrap().as_raw()
    );
    renderer.register_bytes("mem://wallpaper", bytes.clone());
    assert_eq!(renderer.wallpaper_brushes.len(), 0);
    renderer.render_snapshot(0xffffff, &list).unwrap();
    let bitmap = renderer.bitmaps.peek("mem://wallpaper").unwrap().clone();
    renderer.bitmaps = resource_cache::ResourceCache::new(0, 0);
    renderer.cache_bitmap("mem://wallpaper".into(), bitmap);
    renderer.trim_bitmap_cache(&std::collections::HashSet::new());
    assert_eq!(renderer.wallpaper_brushes.len(), 0);
    assert!(renderer.bitmaps.is_empty());
    renderer.render_snapshot(0xffffff, &list).unwrap();
    renderer.set_transparent(true);
    assert!(renderer.bitmaps.is_empty());
    assert_eq!(renderer.bitmaps.bytes(), 0);
    assert_eq!(renderer.wallpaper_brushes.len(), 0);
    assert_eq!(
        renderer.image_bytes("mem://wallpaper"),
        Some(bytes.as_slice())
    );
    let _replacement = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert!(renderer.bitmaps["mem://wallpaper"].is_some());
    renderer.forget_bytes_with_prefix("mem://wall");
    assert!(renderer.bitmaps.is_empty());
    assert_eq!(renderer.wallpaper_brushes.len(), 0);
    assert!(!renderer.has_bytes("mem://wallpaper"));
}

#[test]
fn remote_source_lru_is_bounded_and_keeps_explicit_pdf_sources() {
    let mut renderer = Renderer::new().unwrap();
    renderer.remote_byte_sources = resource_cache::ResourceCache::new(2, 8);
    renderer.register_bytes("mem://pdf/fixture#0", vec![9; 16]);
    renderer.register_bytes("https://example.test/a", vec![1; 4]);
    renderer.register_bytes("https://example.test/b", vec![2; 4]);
    assert!(renderer.has_bytes("https://example.test/a"));
    renderer.register_bytes("https://example.test/c", vec![3; 4]);
    assert_eq!(renderer.remote_byte_sources.bytes(), 8);
    assert!(renderer.has_bytes("https://example.test/a"));
    assert!(!renderer.has_bytes("https://example.test/b"));
    assert!(renderer.has_bytes("https://example.test/c"));
    assert_eq!(
        renderer.image_bytes("mem://pdf/fixture#0"),
        Some([9; 16].as_slice())
    );
    renderer.forget_remote_images();
    assert_eq!(renderer.remote_byte_sources.bytes(), 0);
    assert!(renderer.has_bytes("mem://pdf/fixture#0"));
}

#[test]
fn remote_source_eviction_preserves_decoded_images_until_their_own_budget_expires() {
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    let bytes = image_fixture();
    let url = "https://example.test/image.png";
    renderer.register_bytes(url, bytes.clone());
    renderer.ensure_bitmap(url);
    assert!(renderer.bitmaps[url].is_some());
    renderer.remote_byte_sources = resource_cache::ResourceCache::new(0, 0);
    assert!(!renderer.has_bytes(url));
    assert!(renderer.has_cached_image(url));
    renderer.forget_remote_images();
    assert!(!renderer.has_cached_image(url));
    assert!(renderer.bitmaps.is_empty());
}

#[test]
fn remote_thumbnails_decode_registered_bytes_and_follow_source_invalidation() {
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    let bytes = image_fixture();
    let url = "https://example.test/image.png";
    let thumbnail = thumbnail_key(url, 8);
    assert_eq!(bitmap_source(&thumbnail), url);
    renderer.register_bytes(url, bytes.clone());
    renderer.ensure_thumbnail(url, 8);
    let bitmap = renderer.bitmaps[&thumbnail].as_ref().unwrap();
    // SAFETY: The thumbnail belongs to this renderer's current target.
    let size = unsafe { bitmap.GetPixelSize() };
    assert!(size.width <= 8 && size.height <= 8);
    assert!(size.width > 0 && size.height > 0);
    renderer.register_bytes(url, bytes);
    assert!(!renderer.bitmaps.contains_key(&thumbnail));
    renderer.ensure_thumbnail(url, 8);
    assert!(renderer.bitmaps[&thumbnail].is_some());
    renderer.forget_remote_images();
    assert!(renderer.bitmaps.is_empty());
    assert!(!renderer.has_bytes(url));
}

fn local_image_commands(source: &str) -> (DrawList, (String, [u32; 4])) {
    let viewport = Rect::from_size(0.0, 0.0, 80.0, 60.0);
    let mut list = DrawList::new();
    list.image(Rect::from_size(0.0, 0.0, 20.0, 20.0), source, "");
    list.image_thumbnail(Rect::from_size(20.0, 0.0, 12.0, 12.0), source, "");
    list.rounded_surface(Rect::from_size(40.0, 0.0, 20.0, 20.0), 4.0, 0xffffff);
    crate::ui::background::apply(
        &mut list,
        source,
        (80, 60),
        viewport,
        theme::tokens().palette(false),
    );
    let image_rect = list
        .cmds()
        .iter()
        .find_map(|command| match command {
            DrawCmd::WallpaperSurface { image_rect, .. } => Some(*image_rect),
            _ => None,
        })
        .unwrap();
    (list, wallpaper_brush_key(source, &image_rect))
}

#[test]
fn local_file_reentry_refreshes_full_thumbnail_and_wallpaper_after_in_place_replace() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("image.png");
    let first_bytes = image_fixture();
    let replacement = crate::ui::math_layout::png("xxxxxxxx", 16.0, 0x123456, 2.0).unwrap();
    assert_ne!(first_bytes.len(), replacement.len());
    std::fs::write(&path, first_bytes).unwrap();
    let source = path.to_str().unwrap();
    let thumbnail = thumbnail_key(source, 12);
    let (list, brush_key) = local_image_commands(source);
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    let full = renderer.bitmaps[source].as_ref().unwrap().clone();
    let preview = renderer.bitmaps[&thumbnail].as_ref().unwrap().clone();
    let wallpaper = renderer.wallpaper_brushes.get(&brush_key).unwrap().clone();
    assert_eq!(renderer.local_images.checks, 1);
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert_eq!(renderer.local_images.checks, 1);
    assert_eq!(
        full.as_raw(),
        renderer.bitmaps[source].as_ref().unwrap().as_raw()
    );

    renderer
        .render_snapshot(0xffffff, &DrawList::new())
        .unwrap();
    std::fs::write(&path, &replacement).unwrap();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert_eq!(renderer.local_images.checks, 2);
    assert_ne!(
        full.as_raw(),
        renderer.bitmaps[source].as_ref().unwrap().as_raw()
    );
    assert_ne!(
        preview.as_raw(),
        renderer.bitmaps[&thumbnail].as_ref().unwrap().as_raw()
    );
    assert_ne!(
        wallpaper.as_raw(),
        renderer.wallpaper_brushes.get(&brush_key).unwrap().as_raw()
    );
    // SAFETY: The new local bitmap is owned by the current snapshot target.
    let size = unsafe { renderer.bitmaps[source].as_ref().unwrap().GetPixelSize() };
    let dimensions = crate::ui::imginfo::dimensions_from_bytes(&replacement).unwrap();
    assert_eq!((size.width, size.height), dimensions);
}

#[test]
fn local_negative_cache_retries_on_reentry_with_unchanged_mtime_and_length() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("image.png");
    let valid = image_fixture();
    std::fs::write(&path, vec![0; valid.len()]).unwrap();
    let modified = path.metadata().unwrap().modified().unwrap();
    let source = path.to_str().unwrap();
    let thumbnail = thumbnail_key(source, 12);
    let (list, _) = local_image_commands(source);
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert!(renderer.bitmaps[source].is_none());
    assert!(renderer.bitmaps[&thumbnail].is_none());
    std::fs::write(&path, valid).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert!(renderer.bitmaps[source].is_none());
    assert_eq!(renderer.local_images.checks, 1);
    renderer
        .render_snapshot(0xffffff, &DrawList::new())
        .unwrap();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert!(renderer.bitmaps[source].is_some());
    assert!(renderer.bitmaps[&thumbnail].is_some());
    assert_eq!(renderer.local_images.checks, 2);
}

#[test]
fn explicit_local_file_events_invalidate_visible_variants_and_preserve_protocol_resources() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("image.png");
    let bytes = image_fixture();
    std::fs::write(&path, &bytes).unwrap();
    let source = path.to_str().unwrap();
    let thumbnail = thumbnail_key(source, 12);
    let (list, _) = local_image_commands(source);
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(80, 60, 96.0).unwrap();
    renderer.render_snapshot(0xffffff, &list).unwrap();
    let full = renderer.bitmaps[source].as_ref().unwrap().clone();
    for key in ["mem://pdf/page#0", "https://example.test/image.png"] {
        renderer.register_bytes(key, bytes.clone());
        renderer.ensure_bitmap(key);
    }
    renderer.cache_bitmap("math://test".into(), Some(full.clone()));
    renderer.invalidate_local_image(&path, false);
    assert!(!renderer.bitmaps.contains_key(source));
    assert!(!renderer.bitmaps.contains_key(&thumbnail));
    assert_eq!(renderer.wallpaper_brushes.len(), 0);
    assert!(renderer.bitmaps["mem://pdf/page#0"].is_some());
    assert!(renderer.bitmaps["https://example.test/image.png"].is_some());
    assert!(renderer.bitmaps["math://test"].is_some());
    renderer.render_snapshot(0xffffff, &list).unwrap();
    assert_ne!(
        full.as_raw(),
        renderer.bitmaps[source].as_ref().unwrap().as_raw()
    );
    assert_eq!(renderer.local_images.checks, 2);
    renderer.invalidate_local_image(directory.path(), true);
    assert!(!renderer.bitmaps.contains_key(source));
    assert!(!renderer.bitmaps.contains_key(&thumbnail));
    assert!(renderer.bitmaps["mem://pdf/page#0"].is_some());
}

#[test]
fn local_bitmap_upload_copies_full_and_partial_bands_without_locking_the_source() {
    use windows::Win32::Graphics::Imaging::WICRect;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("bands.png");
    let mut renderer = Renderer::new().unwrap();
    let source_snapshot = renderer.prepare_snapshot(400, 800, 96.0).unwrap();
    let mut source = DrawList::new();
    source.rect(Rect::from_size(0.0, 0.0, 400.0, 655.0), 0x123456);
    source.rect(Rect::from_size(0.0, 655.0, 400.0, 145.0), 0xabcdef);
    renderer.render_snapshot(0, &source).unwrap();
    renderer.save_snapshot(&source_snapshot, &path).unwrap();

    let snapshot = renderer.prepare_snapshot(400, 800, 96.0).unwrap();
    let target = renderer.target.as_ref().unwrap();
    let bitmap = decode_bitmap(
        &renderer.d2d,
        renderer.wic.as_ref().unwrap(),
        target,
        path.to_str().unwrap(),
    )
    .unwrap();
    // Keep the decoded bitmap alive while replacing its source on disk.
    std::fs::write(&path, b"replaced").unwrap();
    // SAFETY: The completed bitmap is independent of the overwritten file;
    // drawing and reading the snapshot occur on their owning thread.
    unsafe {
        target.BeginDraw();
        target.DrawBitmap(
            &bitmap,
            None,
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
        target.EndDraw(None, None).unwrap();
        for (row, expected) in [
            (0, [0x56, 0x34, 0x12, 0xff]),
            (654, [0x56, 0x34, 0x12, 0xff]),
            (655, [0xef, 0xcd, 0xab, 0xff]),
            (799, [0xef, 0xcd, 0xab, 0xff]),
        ] {
            let mut pixel = [0; 4];
            snapshot
                .bitmap
                .CopyPixels(
                    &WICRect {
                        X: 0,
                        Y: row,
                        Width: 1,
                        Height: 1,
                    },
                    4,
                    &mut pixel,
                )
                .unwrap();
            assert_eq!(pixel, expected, "row {row}");
        }
    }
}
