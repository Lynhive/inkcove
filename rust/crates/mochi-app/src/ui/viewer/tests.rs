use super::*;
use crate::ui::draw::DrawCmd;
use std::path::PathBuf;

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn detection_follows_the_file_viewer_table() {
    assert_eq!(detect(Path::new("a/b.MD")), Kind::Text);
    assert_eq!(detect(Path::new("空间.mcanvas")), Kind::Canvas);
    assert_eq!(detect(Path::new("pic.PNG")), Kind::Image);
    assert_eq!(detect(Path::new("x.pdf")), Kind::Pdf);
    assert_eq!(
        detect(Path::new("site.link.json")),
        Kind::Link,
        "`.link.json` 先于扩展名判断"
    );
    assert_eq!(detect(Path::new("data.json")), Kind::Code("json".into()));
    assert_eq!(detect(Path::new("main.rs")), Kind::Code("rust".into()));
    assert_eq!(detect(Path::new("deck.pptx")), Kind::Presentation);
    assert_eq!(detect(Path::new("old.ppt")), Kind::LegacyPresentation);
    assert_eq!(detect(Path::new("index.htm")), Kind::Html);
    assert_eq!(detect(Path::new("weird.xyz")), Kind::Unsupported);
    assert_eq!(format_size(512), "512 B");
    assert_eq!(format_size(2048), "2.00 KB");
    assert_eq!(format_size(3 * 1024 * 1024), "3.00 MB");
}

#[test]
fn image_zoom_is_clamped_and_reset_restores_defaults() {
    let mut s = ImageState::new(Some((800, 600)), 1234);
    for _ in 0..20 {
        s.zoom_in();
    }
    assert_eq!(s.scale, 5.0);
    for _ in 0..40 {
        s.zoom_out();
    }
    assert!((s.scale - 0.1).abs() < 1e-6);
    s.rotate();
    s.rotate();
    s.rotate();
    s.rotate();
    assert_eq!(s.rotation, 0);
    s.rotate();
    s.offset = (30.0, -10.0);
    s.reset();
    assert_eq!((s.scale, s.rotation, s.offset), (1.0, 0, (0.0, 0.0)));
    assert_eq!(s.natural, Some((800, 600)), "尺寸信息不随重置丢失");
}

#[test]
fn the_image_viewer_paints_toolbar_info_and_the_bitmap() {
    let content = Content::Image(ImageState::new(Some((400, 120)), 958));
    let area = Rect::new(400.0, 68.0, 1200.0, 800.0);
    let lay = layout(area, &content);
    assert_eq!(
        lay.entries
            .iter()
            .filter(|(_, h)| matches!(h, Hit::ZoomIn | Hit::ZoomOut | Hit::Rotate | Hit::Reset))
            .count(),
        4
    );
    let mut list = DrawList::new();
    let path = PathBuf::from("D:/ws/pic.png");
    let model = Model {
        content: &content,
        path: &path,
        image_src: "D:/ws/pic.png",
        now_ms: 0,
        hover: None,
    };
    paint(
        &mut list,
        area,
        &lay,
        &model,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(
        t.contains(&"100%".to_owned())
            && t.contains(&"400 × 120".to_owned())
            && t.contains(&"958 B".to_owned()),
        "{t:?}"
    );
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Image { src, .. } if src == "D:/ws/pic.png")));
    assert!(list.finish().is_ok());

    let broken = Content::Image(ImageState::new(None, 0));
    let broken_lay = layout(area, &broken);
    let mut broken_zh = DrawList::new();
    paint(
        &mut broken_zh,
        area,
        &broken_lay,
        &Model {
            content: &broken,
            ..model
        },
        theme::tokens().palette(false),
    );
    assert!(texts(&broken_zh).contains(&"加载图片失败".to_owned()));
    mochi_i18n::with_locale("en", || {
        let mut broken_en = DrawList::new();
        paint(
            &mut broken_en,
            area,
            &broken_lay,
            &Model {
                content: &broken,
                ..model
            },
            theme::tokens().palette(false),
        );
        assert!(texts(&broken_en).contains(&"Failed to load image".to_owned()));
    });
}

#[test]
fn the_code_viewer_numbers_lines_and_colors_tokens() {
    let content = Content::Code(CodeState::new(
        "rust",
        "fn main() {\n    let x = 1; // hi\n}\n",
    ));
    let area = Rect::new(400.0, 68.0, 1200.0, 800.0);
    let path = PathBuf::from("main.rs");

    let lay = layout(area, &content);
    assert!(lay.entries.iter().any(|(_, h)| *h == Hit::Copy));
    let mut list = DrawList::new();
    let model = Model {
        content: &content,
        path: &path,
        image_src: "",
        now_ms: 0,
        hover: None,
    };
    paint(
        &mut list,
        area,
        &lay,
        &model,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    for expected in ["Rust", "4 行", "只读", "复制", "1", "2", "3", "fn", "// hi"] {
        assert!(t.iter().any(|s| s == expected), "缺 {expected}: {t:?}");
    }
    assert!(list.cmds().iter().any(
        |c| matches!(c, DrawCmd::Text { color, .. } if *color == highlight::color(highlight::Token::Keyword, false))
    ));
    assert!(list.finish().is_ok());

    mochi_i18n::with_locale("en", || {
        let lay_en = layout(area, &content);
        assert!(lay_en.entries.iter().any(|(_, h)| *h == Hit::Copy));
        let mut list_en = DrawList::new();
        paint(
            &mut list_en,
            area,
            &lay_en,
            &model,
            theme::tokens().palette(false),
        );
        let t_en = texts(&list_en);
        for expected in [
            "Rust",
            "4 lines",
            "Read-only",
            "Copy",
            "1",
            "2",
            "3",
            "fn",
            "// hi",
        ] {
            assert!(
                t_en.iter().any(|s| s == expected),
                "缺 {expected}: {t_en:?}"
            );
        }
        assert!(list_en.finish().is_ok());
    });
}

#[test]
fn link_files_parse_the_json_and_paint_the_card() {
    let l = LinkState::parse(
        r#"{"url":"https://a.b","title":"","description":"d","cached":true,"cachedAt":"2026-01-01T00:00:00Z"}"#,
        "fallback",
    )
    .unwrap();
    assert_eq!(l.title, "fallback", "空标题退回文件名");
    assert!(l.cached);
    assert!(
        LinkState::parse(r#"{"title":"x"}"#, "f").is_none(),
        "没有 url 不是链接文件"
    );
    let content = Content::Link(l);
    let area = Rect::new(400.0, 68.0, 1200.0, 800.0);
    let path = PathBuf::from("site.link.json");
    let model = Model {
        content: &content,
        path: &path,
        image_src: "",
        now_ms: 0,
        hover: None,
    };

    let lay = layout(area, &content);
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &lay,
        &model,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    for expected in [
        "fallback",
        "d",
        "https://a.b",
        "在浏览器中打开",
        "刷新缓存",
        "已缓存",
        "上次缓存：2026-01-01T00:00:00Z",
        "缓存内容为空",
    ] {
        assert!(t.iter().any(|s| s == expected), "缺 {expected}: {t:?}");
    }
    assert!(list.finish().is_ok());

    mochi_i18n::with_locale("en", || {
        let lay_en = layout(area, &content);
        let mut list_en = DrawList::new();
        paint(
            &mut list_en,
            area,
            &lay_en,
            &model,
            theme::tokens().palette(false),
        );
        let t_en = texts(&list_en);
        for expected in [
            "fallback",
            "d",
            "https://a.b",
            "Open in Browser",
            "Refresh Cache",
            "Cached",
            "Last cached: 2026-01-01T00:00:00Z",
            "Cached content is empty",
        ] {
            assert!(
                t_en.iter().any(|s| s == expected),
                "缺 {expected}: {t_en:?}"
            );
        }
        assert!(list_en.finish().is_ok());
    });
}

#[test]
fn pdf_pages_stack_vertically_at_800_wide_and_visibility_prefetches_neighbours() {
    let mut s = PdfState::new();
    assert!(s.loading);
    s.loaded(vec![(612.0, 792.0); 5]);
    assert_eq!(s.page_count(), 5);
    let body = Rect::new(0.0, 41.0, 1000.0, 741.0);
    let rects = pdf_page_rects(body, &s);
    assert_eq!(rects[0].width(), 800.0);
    assert_eq!(rects[0].left, 100.0, "居中");
    assert!((rects[0].height() - 800.0 * 792.0 / 612.0).abs() < 0.01);
    assert_eq!(rects[1].top, rects[0].bottom + PDF_GAP + PDF_LABEL_H);
    assert!(pdf_content_height(body, &s) > 5.0 * 1000.0);
    assert_eq!(
        pdf_visible_pages(body, &s),
        vec![0, 1],
        "首屏只见第一页，预取下一页"
    );
    s.scroll = rects[2].top - body.top;
    assert_eq!(pdf_visible_pages(body, &s), vec![1, 2, 3]);
    assert_eq!(pdf_current_page(body, &s), 3);
    assert_eq!(
        PdfState::page_key(Path::new("D:/a.pdf"), 2),
        "mem://pdf/D:/a.pdf#2"
    );

    let content = Content::Pdf(s);
    let area = Rect::new(0.0, 0.0, 1000.0, 741.0);
    let lay = layout(area, &content);
    assert!(lay.entries.iter().any(|(_, h)| *h == Hit::PdfReload));
    assert_eq!(
        lay.entries
            .iter()
            .filter(|(_, h)| matches!(h, Hit::PdfTool(_)))
            .count(),
        5
    );
    let mut list = DrawList::new();
    let path = PathBuf::from("D:/a.pdf");
    let model = Model {
        content: &content,
        path: &path,
        image_src: "",
        now_ms: 0,
        hover: None,
    };
    paint(
        &mut list,
        area,
        &lay,
        &model,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(
        t.contains(&"a.pdf".to_owned())
            && t.contains(&"3 / 5".to_owned())
            && t.contains(&"第 3 页".to_owned())
            && t.contains(&"渲染中…".to_owned()),
        "{t:?}"
    );
    assert!(!t.contains(&"第 1 页".to_owned()), "视口外的页不画");
    assert!(list.finish().is_ok());
}

#[test]
fn unsupported_files_offer_to_open_externally_and_show_the_path() {
    let content = Content::Unsupported { message: None };
    let area = Rect::new(400.0, 68.0, 1200.0, 800.0);
    let path = PathBuf::from("D:/ws/weird.xyz");
    let model = Model {
        content: &content,
        path: &path,
        image_src: "",
        now_ms: 0,
        hover: None,
    };

    let lay = layout(area, &content);
    let (btn, _) = lay
        .entries
        .iter()
        .find(|(_, h)| *h == Hit::OpenExternal)
        .unwrap();
    assert_eq!(
        lay.hit((btn.left + btn.right) / 2.0, (btn.top + btn.bottom) / 2.0),
        Some(Hit::OpenExternal)
    );
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &lay,
        &model,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(t.contains(&"不支持的文件类型".to_owned()));
    assert!(t.contains(&"此文件类型暂不支持在墨池内直接预览".to_owned()));
    assert!(t.contains(&"使用外部应用打开".to_owned()));
    assert!(t.iter().any(|s| s.ends_with("weird.xyz")));
    assert!(list.finish().is_ok());

    mochi_i18n::with_locale("en", || {
        let lay_en = layout(area, &content);
        let (btn_en, _) = lay_en
            .entries
            .iter()
            .find(|(_, h)| *h == Hit::OpenExternal)
            .unwrap();
        assert_eq!(
            lay_en.hit(
                (btn_en.left + btn_en.right) / 2.0,
                (btn_en.top + btn_en.bottom) / 2.0
            ),
            Some(Hit::OpenExternal)
        );
        let mut list_en = DrawList::new();
        paint(
            &mut list_en,
            area,
            &lay_en,
            &model,
            theme::tokens().palette(false),
        );
        let t_en = texts(&list_en);
        assert!(t_en.contains(&"Unsupported File Type".to_owned()));
        assert!(t_en.contains(&"This file type cannot be previewed in Inkcove".to_owned()));
        assert!(t_en.contains(&"Open with External Application".to_owned()));
        assert!(t_en.iter().any(|s| s.ends_with("weird.xyz")));
        assert!(list_en.finish().is_ok());
    });
}

#[test]
fn universal_loader_opens_text_utf16_plain_html_and_binary_hex_preview() {
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();

    let plain_html = dir.join("page.html");
    std::fs::write(&plain_html, "<!doctype html><h1>Hello</h1>").unwrap();
    assert!(matches!(
        load(&plain_html, &Kind::Html),
        Content::Unsupported { message: None }
    ));
    match load_universal(&plain_html) {
        Some(UniversalLoad::Viewer(Content::Code(code))) => {
            assert_eq!(code.language, "xml");
            assert!(code.text().contains("<h1>Hello</h1>"));
        }
        other => panic!("expected Code viewer for plain html, got {other:?}"),
    }

    let custom_text = dir.join("custom.foobar");
    std::fs::write(&custom_text, "alpha = 42\nbeta = true\n").unwrap();
    match load_universal(&custom_text) {
        Some(UniversalLoad::EditableText {
            content,
            source_mode,
        }) => {
            assert!(source_mode);
            assert_eq!(content, "alpha = 42\nbeta = true\n");
        }
        other => panic!("expected EditableText for unknown text file, got {other:?}"),
    }

    let utf16_file = dir.join("exported.reg");
    let mut utf16_bytes = vec![0xFF, 0xFE];
    for unit in "Windows Registry Editor\r\n[HKEY_CURRENT_USER]\r\n".encode_utf16() {
        utf16_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&utf16_file, &utf16_bytes).unwrap();
    match load_universal(&utf16_file) {
        Some(UniversalLoad::EditableText { content, .. }) => {
            assert!(content.contains("Windows Registry Editor"));
            assert!(content.contains("[HKEY_CURRENT_USER]"));
        }
        other => panic!("expected UTF-16 LE BOM text decode, got {other:?}"),
    }

    let bin_file = dir.join("sample.bin");
    std::fs::write(&bin_file, b"\x7FELF\x00\x01\x02\x03Hello\xFF").unwrap();
    match load_universal(&bin_file) {
        Some(UniversalLoad::Viewer(Content::Code(code))) => {
            let text = code.text();
            assert!(text.contains("sample.bin"), "{text}");
            assert!(
                text.contains("00000000  7f 45 4c 46 00 01 02 03  48 65 6c 6c 6f ff"),
                "{text}"
            );
            assert!(text.contains("|.ELF....Hello.|"), "{text}");
        }
        other => panic!("expected Hex Code preview for binary file, got {other:?}"),
    }
}
