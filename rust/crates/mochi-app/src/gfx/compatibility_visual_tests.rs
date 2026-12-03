use super::*;
use crate::ui::{document, imginfo, theme};
use std::path::Path;

#[test]
fn wave3_media_formats_data_uri_ico_and_magic_bytes_decode_via_direct2d() {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut renderer = Renderer::new().unwrap();
    let _snapshot = renderer.prepare_snapshot(200, 200, 96.0).unwrap();
    let wic = renderer.wic.as_ref().unwrap();
    let target = renderer.target.as_ref().unwrap();

    // 1. data:image/svg+xml URL-encoded
    let svg_uri = "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A//www.w3.org/2000/svg%22%20width%3D%2288%22%20height%3D%2224%22%3E%3Crect%20width%3D%2288%22%20height%3D%2224%22%20rx%3D%224%22%20fill%3D%22%232563eb%22/%3E%3C/svg%3E";
    assert_eq!(imginfo::source_dimensions(svg_uri), Some((88, 24)));
    let bmp = decode_bitmap(&renderer.d2d, wic, target, svg_uri).unwrap();
    // SAFETY: `bmp` 属于当前测试渲染目标。
    let size = unsafe { bmp.GetPixelSize() };
    assert_eq!((size.width, size.height), (88, 24));

    // 2. data:image/svg+xml;base64
    let svg_b64 = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI0MCIgaGVpZ2h0PSI0MCI+PGNpcmNsZSBjeD0iMjAiIGN5PSIyMCIgcj0iMTgiIGZpbGw9IiMxMGI5ODEiLz48L3N2Zz4=";
    assert_eq!(imginfo::source_dimensions(svg_b64), Some((40, 40)));
    let bmp = decode_bitmap(&renderer.d2d, wic, target, svg_b64).unwrap();
    // SAFETY: `bmp` 属于当前测试渲染目标。
    let size = unsafe { bmp.GetPixelSize() };
    assert_eq!((size.width, size.height), (40, 40));

    // 3. Extensionless local SVG file decoded purely by magic bytes
    let dir = tempfile::tempdir().unwrap();
    let logo_bytes =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../public/logo.svg"))
            .unwrap();
    let extensionless_svg = dir.path().join("cached_badge_no_ext");
    std::fs::write(&extensionless_svg, &logo_bytes).unwrap();
    assert_eq!(imginfo::dimensions(&extensionless_svg), Some((512, 512)));
    let bmp = decode_bitmap(
        &renderer.d2d,
        wic,
        target,
        extensionless_svg.to_str().unwrap(),
    )
    .unwrap();
    // SAFETY: `bmp` 属于当前测试渲染目标。
    let size = unsafe { bmp.GetPixelSize() };
    assert_eq!((size.width, size.height), (512, 512));

    // 4. Local path query & fragment stripping + parent normalization
    let resolved = document::resolve_image_src(
        "docs/../public/logo.svg?raw=true#gh-dark-mode-only",
        Some(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .as_path(),
        ),
    );
    assert!(!resolved.contains('?') && !resolved.contains('#'));
    assert!(Path::new(&resolved).exists());

    // 5. ICO header dimensions (0 encodes 256)
    let mut ico = vec![0u8; 22];
    ico[2] = 1; // type = ICO
    ico[4] = 1; // count = 1
    ico[6] = 0; // width 256
    ico[7] = 32; // height 32
    assert_eq!(imginfo::dimensions_from_bytes(&ico), Some((256, 32)));
}

#[test]
fn wave3_clickable_inline_badge_resolves_link_and_paints_image() {
    let svg_uri = "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A//www.w3.org/2000/svg%22%20width%3D%2280%22%20height%3D%2222%22%3E%3Crect%20width%3D%2280%22%20height%3D%2222%22%20fill%3D%22%232563eb%22/%3E%3C/svg%3E";
    let source = format!(
        "状态 [![Build]({svg_uri})](https://ci.example.test) 与 <a href=\"https://docs.example.test\"><img src=\"{svg_uri}\" alt=\"Docs\" width=\"60\" height=\"22\"></a>\n"
    );
    let mut pane = crate::view::DocPane::default();
    let area = Rect::from_size(0.0, 0.0, 720.0, 400.0);
    pane.ensure(area, None, Some(&source), None);
    assert_eq!(pane.layout_lines()[0].inline_images.len(), 2);

    // Clicking inside the first badge resolves to https://ci.example.test
    let frames = document::inline_image_frames(&pane.layout_lines()[0], area, 0.0);
    assert_eq!(frames.len(), 2);
    let (badge1_rect, badge1_meta) = frames[0];
    assert_eq!(
        badge1_meta.target.as_deref(),
        Some("https://ci.example.test")
    );
    let hit1 = pane.link_at(
        area,
        &source,
        0.0,
        (badge1_rect.left + badge1_rect.right) / 2.0,
        (badge1_rect.top + badge1_rect.bottom) / 2.0,
    );
    assert_eq!(hit1.as_deref(), Some("https://ci.example.test"));

    let (badge2_rect, badge2_meta) = frames[1];
    assert_eq!(
        badge2_meta.target.as_deref(),
        Some("https://docs.example.test")
    );
    let hit2 = pane.link_at(
        area,
        &source,
        0.0,
        (badge2_rect.left + badge2_rect.right) / 2.0,
        (badge2_rect.top + badge2_rect.bottom) / 2.0,
    );
    assert_eq!(hit2.as_deref(), Some("https://docs.example.test"));

    // Painting emits DrawCmd::Image for both inline badges
    let mut list = DrawList::new();
    let palette = theme::tokens().palette(false);
    pane.paint(&mut list, area, 0.0, &palette);
    let painted_images = list
        .cmds()
        .iter()
        .filter(|cmd| matches!(cmd, DrawCmd::Image { src, .. } if src == svg_uri))
        .count();
    assert_eq!(painted_images, 2);
}

#[test]
fn wave4_render_readme_and_compatibility_showcase_snapshots() {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let readme_path = repo_root.join("README.md");
    let readme = std::fs::read_to_string(&readme_path).unwrap();

    let render_doc = |source: &str, base_dir: Option<&Path>, scroll: f32, out_name: &str| {
        // Initialize Renderer BEFORE layout so DirectWrite measurement host is active (matching the real app).
        let mut renderer = Renderer::new().unwrap();
        let snapshot = renderer.prepare_snapshot(960, 1080, 96.0).unwrap();

        let parsed = document::parse_ranged(source);
        let sizer = |src: &str| {
            let resolved = document::resolve_image_src(src, base_dir);
            imginfo::source_dimensions(&resolved)
        };
        let area = Rect::from_size(0.0, 0.0, 960.0, 1080.0);
        let width = document::content_width(area);
        let layout = document::layout_editor(&parsed.blocks, source, None, width, &sizer);
        let palette = theme::tokens().palette(false);
        let mut list = DrawList::new();
        list.rect(area, palette.background);
        document::paint_in(&mut list, area, &layout, scroll, base_dir, &palette);

        renderer
            .present(HWND::default(), palette.background, &list)
            .unwrap();
        // Verify zero failed images in the rendered pass
        for cmd in list.cmds() {
            if let DrawCmd::Image { src, .. } = cmd {
                assert!(
                    renderer.bitmaps.get(src).and_then(|v| v.as_ref()).is_some(),
                    "image failed to decode during visual render of {out_name}: {src}"
                );
            }
        }
        if let Ok(dir) = std::env::var("MOCHI_VISUAL_SNAPSHOT_DIR") {
            let dir = Path::new(&dir);
            let _ = std::fs::create_dir_all(dir);
            renderer
                .save_snapshot(&snapshot, &dir.join(out_name))
                .unwrap();
        }
        layout
    };

    // 1. Real open-source/README.md top + middle section
    let readme_layout = render_doc(&readme, Some(&repo_root), 0.0, "readme_top.png");
    let struct_heading_y = readme_layout
        .headings
        .iter()
        .find(|h| h.text.contains("整理结构化信息"))
        .map(|h| h.y)
        .unwrap();
    render_doc(
        &readme,
        Some(&repo_root),
        (struct_heading_y - 40.0).max(0.0),
        "readme_mid.png",
    );

    // 2. Markdown rendering fixture with headings, badges, links, and tables.
    let badge_blue = "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A//www.w3.org/2000/svg%22%20width%3D%2296%22%20height%3D%2222%22%3E%3Crect%20width%3D%2296%22%20height%3D%2222%22%20rx%3D%224%22%20fill%3D%22%232563eb%22/%3E%3Ctext%20x%3D%2248%22%20y%3D%2215%22%20fill%3D%22%23fff%22%20font-size%3D%2211%22%20text-anchor%3D%22middle%22%3ERust%201.89%3C/text%3E%3C/svg%3E";
    let badge_green = "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A//www.w3.org/2000/svg%22%20width%3D%22104%22%20height%3D%2222%22%3E%3Crect%20width%3D%22104%22%20height%3D%2222%22%20rx%3D%224%22%20fill%3D%22%2316a34a%22/%3E%3Ctext%20x%3D%2252%22%20y%3D%2215%22%20fill%3D%22%23fff%22%20font-size%3D%2211%22%20text-anchor%3D%22middle%22%3EBuild%20Passing%3C/text%3E%3C/svg%3E";
    let showcase = format!(
        concat!(
            "---\n",
            "title: 全生态兼容验证\n",
            "---\n",
            "<div align='center'>\n\n",
            "<img src='public/logo.svg#gh-dark-mode-only' alt='Logo' width='56' height='56'>\n\n",
            "# 墨池全生态解析验收\n\n",
            "[![Rust]({b1})](https://www.rust-lang.org) [![Build]({b2})](https://example.test/ci)\n\n",
            "</div>\n\n",
            "<!-- mochi:block block_00000000-0000-4000-8000-000000000777 -->\n",
            "Setext 二级标题\n",
            "---------------\n\n",
            "<!-- 这是应被隐藏的普通注释 -->\n",
            "标识符 `snake_case` 与普通文本 foo_bar_baz、算式 a * b * c 均不被误斜体；支持 ==重点高亮==、[**加粗**链接](https://en.wikipedia.org/wiki/Rust_(programming_language) \"Wiki\")、[引用链接][guide]、脚注[^1]、按 <kbd>Ctrl+N</kbd>、字面 <code>**不加粗**</code>、实体 &amp; &mdash; &copy; &#x1F600;。<br/>这是 `<br/>` 强制换行的第二行。\n\n",
            "> [!NOTE] GitHub / Obsidian Callout\n",
            "> 支持提示卡片与嵌套引用：\n",
            "> > 第二层嵌套引用，源码字节零改写。\n\n",
            "| 表达式 | 居中列 | 右对齐 |\n",
            "| :--- | :---: | ---: |\n",
            "| `a \\| b` 与 `x | y` | 居中 | 100% |\n\n",
            "inkcove://ai-locate?session=s1&message=m1&title=AI%20%E5%AE%9A%E4%BD%8D%E5%8D%A1&snippet=%E4%B8%8E%E6%96%87%E6%A1%A3%E8%A7%A3%E6%9E%90%E5%AE%8C%E5%85%A8%E5%85%BC%E5%AE%B9\n\n",
            "<hr/>\n\n",
            "[guide]: https://example.test/guide \"指南\"\n",
            "[^1]: 脚注正文支持 **强调** 与行内代码 `fn main()`。\n",
        ),
        b1 = badge_blue,
        b2 = badge_green,
    );
    let showcase_layout = render_doc(&showcase, Some(&repo_root), 0.0, "compat_showcase.png");
    assert!(showcase_layout
        .headings
        .iter()
        .any(|h| h.text == "墨池全生态解析验收"));
    assert!(showcase_layout
        .headings
        .iter()
        .any(|h| h.text == "Setext 二级标题"));
}
