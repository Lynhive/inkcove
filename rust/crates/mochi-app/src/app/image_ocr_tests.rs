use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::*;
use crate::app::workspace_search::run_scoped_workspace_search;
use mochi_core::ai::models::AiProvider;
use mochi_core::ai::tools::host::ToolHost;

/// 使用 Win32 GDI 绘制带真实高对比度中英文文字的 PNG 测试截图，供 `Windows.Media.Ocr` 实机识别验证。
fn synthesize_text_screenshot_png(width: u32, height: u32, lines: &[&str]) -> Vec<u8> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
        SelectObject, SetBkColor, SetTextColor, TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_QUALITY, DIB_RGB_COLORS, FF_DONTCARE,
        FW_BOLD, OUT_TT_PRECIS, SRCCOPY,
    };

    // SAFETY: GDI 内存 DC 与 32 位 DIB 位图按精确宽高分配，write_bytes 长度等于像素缓冲区字节数。
    unsafe {
        let hdc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("create DIB section");
        let old_bmp = SelectObject(hdc, hbmp.into());

        let pixel_len = (width as usize) * (height as usize) * 4;
        // 纯白背景 0xFFFFFFFF
        std::ptr::write_bytes(bits.cast::<u8>(), 0xFF, pixel_len);

        let face: Vec<u16> = "Microsoft YaHei\0".encode_utf16().collect();
        let hfont = CreateFontW(
            -38,
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            DEFAULT_QUALITY,
            FF_DONTCARE.0 as u32,
            PCWSTR(face.as_ptr()),
        );
        let old_font = SelectObject(hdc, hfont.into());
        SetBkColor(hdc, COLORREF(0x00FFFFFF));
        SetTextColor(hdc, COLORREF(0x00000000));

        for (i, line) in lines.iter().enumerate() {
            let wide: Vec<u16> = line.encode_utf16().collect();
            let y = 32 + (i as i32) * 58;
            let _ = TextOutW(hdc, 32, y, &wide);
        }
        // Flush GDI pipeline
        let _ = BitBlt(hdc, 0, 0, 1, 1, Some(hdc), 0, 0, SRCCOPY);

        let raw_bgra = std::slice::from_raw_parts(bits.cast::<u8>(), pixel_len);
        // 封装为标准 32bpp BMP，交由 WIC 编码为紧凑 PNG
        let file_size = 54 + pixel_len;
        let mut bmp = Vec::with_capacity(file_size);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&(width as i32).to_le_bytes());
        bmp.extend_from_slice(&(-(height as i32)).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(pixel_len as u32).to_le_bytes());
        bmp.extend_from_slice(&2835i32.to_le_bytes());
        bmp.extend_from_slice(&2835i32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(raw_bgra);

        SelectObject(hdc, old_font);
        let _ = DeleteObject(hfont.into());
        SelectObject(hdc, old_bmp);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc);

        let (png, orig_w, orig_h) =
            crate::ocr_runtime::thumbnail_png_bytes_and_size(&bmp, width.max(height))
                .expect("encode BMP to PNG via WIC");
        assert_eq!((orig_w, orig_h), (width, height));
        png
    }
}

fn temp_test_workspace(prefix: &str) -> (tempfile::TempDir, PathBuf) {
    let dir_dir = tempfile::Builder::new()
        .prefix(&format!("{prefix}-"))
        .tempdir()
        .unwrap();
    let dir = dir_dir.path().to_path_buf();
    (dir_dir, dir)
}

#[test]
fn windows_native_ocr_recognizes_english_error_and_cjk_without_spurious_spaces() {
    if crate::ocr_runtime::create_ocr_engine().is_err() {
        // 无头环境若未安装任何 Windows OCR 语言包则跳过
        return;
    }
    let png = synthesize_text_screenshot_png(
        920,
        220,
        &["RuntimeError: CUDA out of memory", "注意力矩阵 Softmax"],
    );
    let payload = crate::ocr_runtime::recognize_image_bytes(&png).expect("Windows.Media.Ocr");
    assert_eq!((payload.width, payload.height), (920, 220));
    assert!(
        payload
            .text
            .to_ascii_lowercase()
            .contains("cuda out of memory"),
        "expected English error text in OCR output, got: {:?}",
        payload.text
    );
    // 若当前系统安装了中文 OCR 语言包，还应识别出连续不带多余空格的中文词组
    let has_zh_lang = windows::Globalization::Language::CreateLanguage(
        &windows::core::HSTRING::from("zh-Hans-CN"),
    )
    .ok()
    .and_then(|l| crate::ocr_runtime::is_language_supported(&l).ok())
    .unwrap_or(false);
    if has_zh_lang {
        assert!(
            payload.text.contains("注意力矩阵"),
            "expected CJK phrase without artificial spaces, got: {:?}",
            payload.text
        );
    }
    assert!(
        payload
            .lines
            .iter()
            .flat_map(|l| &l.words)
            .all(|w| w.rect.x >= 0.0 && w.rect.w > 0.0 && w.rect.x + w.rect.w <= 1.001),
        "all OCR word boxes must be normalized inside [0..1]"
    );
}

#[test]
fn ctrl_shift_f_hits_third_screenshot_and_click_scrolls_to_image_with_bounding_boxes() {
    if crate::ocr_runtime::create_ocr_engine().is_err() {
        return;
    }
    let (_temp_dir, root) = temp_test_workspace("xray_search_jump");
    let assets_dir = root.join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();

    let shot1 = synthesize_text_screenshot_png(760, 180, &["Epoch 1/20 loss=0.412"]);
    let shot2 = synthesize_text_screenshot_png(760, 180, &["Epoch 2/20 loss=0.289"]);
    let shot3 = synthesize_text_screenshot_png(880, 200, &["RuntimeError: CUDA out of memory"]);
    std::fs::write(assets_dir.join("shot1.png"), &shot1).unwrap();
    std::fs::write(assets_dir.join("shot2.png"), &shot2).unwrap();
    std::fs::write(assets_dir.join("shot3.png"), &shot3).unwrap();

    let mut md = String::from("# 深度学习排错\n\n");
    md.push_str("第一张训练曲线：\n\n![](./assets/shot1.png)\n\n");
    for idx in 1..=35 {
        md.push_str(&format!(
            "排查记录第 {idx} 段：检查 DataLoader 预取队列、梯度累积步长与混合精度配置。\n\n"
        ));
    }
    md.push_str("第二张验证集日志：\n\n![](./assets/shot2.png)\n\n");
    for idx in 36..=70 {
        md.push_str(&format!(
            "排查记录第 {idx} 段：对比 batch_size=64 与 activation checkpointing 峰值显存开销。\n\n"
        ));
    }
    md.push_str("第三张崩溃现场终端截图：\n\n![](./assets/shot3.png)\n");
    let note_path = root.join("深度学习排错.md");
    std::fs::write(&note_path, &md).unwrap();

    let fixture = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(fixture.service()).unwrap();
    app.open_workspace(HWND::default(), root.clone(), false)
        .unwrap();
    let index = Arc::clone(&app.shell.workspace().unwrap().index);
    let _ = index.run_full_index();

    let indexed_count = crate::ocr_runtime::index_workspace_images_now(&root).unwrap();
    assert!(
        indexed_count >= 3,
        "expected at least 3 screenshots indexed, got {indexed_count}"
    );

    let cancel = AtomicBool::new(false);
    let res = run_scoped_workspace_search(
        &root,
        Arc::clone(&index),
        None,
        "CUDA out of memory",
        &mochi_core::search::SearchOptions::default(),
        search::SearchScope::DocumentContent,
        &cancel,
    );
    assert_eq!(res.groups.len(), 1);
    let m = &res.groups[0].matches[0];
    assert!(
        m.content
            .contains("命中《深度学习排错.md》第 3 张截图内的文字"),
        "unexpected match preview: {}",
        m.content
    );
    let loc = m.image_ocr_location.as_ref().expect("image_ocr_location");
    assert_eq!(loc.ordinal, 3);
    assert!(!loc.is_pdf_page);
    assert!(!loc.boxes.is_empty());

    // 模拟用户在 Ctrl+Shift+F 面板点击该条截图命中项
    app.editor_area = Rect::new(240.0, 52.0, 1200.0, 760.0);
    app.open_search();
    if let Some(s) = app.overlays.search.as_mut() {
        s.query.set_text("CUDA out of memory");
        s.apply_result(res);
        s.selected = 0;
    }
    app.open_selected_search_row();

    assert_eq!(app.active_file_path().as_deref(), Some(note_path.as_path()));
    let scroll_after_jump = app.shell.active_scroll();
    assert!(
        scroll_after_jump > 500.0,
        "expected editor to scroll down to the 3rd screenshot, got scroll={scroll_after_jump}"
    );

    // 绘制命中框与提示胶囊，验证第 3 张插图在当前视口可见且胶囊点击/Esc 可关闭
    let palette = crate::ui::theme::configured_palette(false);
    app.list.clear();
    app.paint_note_ocr_highlight(app.editor_area, &palette);
    assert!(
        !app.list.is_empty(),
        "expected glowing bounding box draw commands"
    );
    let badge = app
        .image_ocr
        .highlight
        .as_ref()
        .expect("active highlight")
        .badge_rect;
    assert!(!badge.is_empty());

    // 按 Esc 关闭图像框选高亮
    assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
    assert!(app.image_ocr.highlight.is_none());
}

#[test]
fn ai_auto_attaches_wic_thumbnails_for_vision_and_ocr_text_for_non_vision_models() {
    let (_temp_dir, root) = temp_test_workspace("xray_ai_vision");
    let assets_dir = root.join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();

    // 生成一张超宽 1800x420 的高清截图，验证 WIC 自动缩放到 <= 1024px
    let large_png =
        synthesize_text_screenshot_png(1800, 420, &["RuntimeError: CUDA out of memory"]);
    let img_path = assets_dir.join("17315.png");
    std::fs::write(&img_path, &large_png).unwrap();

    let note_path = root.join("架构复盘.md");
    std::fs::write(
        &note_path,
        "# 架构复盘\n\n线上推理崩了，报错截图如下：\n\n![](assets/17315.png)\n",
    )
    .unwrap();

    // 预写入侧车 OCR 记录，确保即使无 OCR 语言包的机器也能验证 AI 降级与元数据链路
    let store = mochi_core::image_ocr::ImageOcrStore::open(&root).unwrap();
    store
        .upsert(
            "assets/17315.png",
            large_png.len() as u64,
            12345,
            &mochi_core::image_ocr::OcrDocumentPayload {
                width: 1800,
                height: 420,
                text: "RuntimeError: CUDA out of memory".into(),
                lines: Vec::new(),
            },
        )
        .unwrap();

    let fixture = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(fixture.service()).unwrap();
    app.open_workspace(HWND::default(), root.clone(), false)
        .unwrap();
    assert!(app.open_file_from_ui(&note_path));

    // 1. 多模态视觉模型（如 gpt-4o）：自动生成 <= 1024px 的紧凑 PNG Data URL 附入 images，且不污染 display
    let vision_provider = AiProvider {
        id: "openai".into(),
        name: "OpenAI".into(),
        base_url: "https://api.openai.com/v1".into(),
        api_key: "sk-test".into(),
        model: "gpt-4o".into(),
        stream: true,
        protocol: "openai-completions".into(),
    };
    let mut vision_images = Vec::new();
    let mut vision_attachment =
        mochi_core::ai::attachments::prepare("帮我分析当前笔记里的报错图", &[], 0).unwrap();
    app.attach_auto_note_illustrations(
        &vision_provider,
        &mut vision_images,
        &mut vision_attachment,
    );
    assert_eq!(vision_images.len(), 1);
    assert!(vision_images[0].starts_with("data:image/png;base64,"));
    assert_eq!(vision_attachment.display, "帮我分析当前笔记里的报错图");
    assert!(vision_attachment.content.contains("【笔记插图视觉感知】"));
    assert!(vision_attachment
        .content
        .to_ascii_lowercase()
        .contains("cuda out of memory"));

    // 传入 `max_edge = 800`，检查返回的原图尺寸和 OCR 文本。
    let host = app.ai.host.as_ref().expect("AppHost initialized");
    let inspected = host.inspect_workspace_image(&img_path, 800).unwrap();
    assert_eq!((inspected.width, inspected.height), (1800, 420));
    assert!(
        inspected
            .ocr_text
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .contains("cuda out of memory"),
        "unexpected ocr_text: {:?}",
        inspected.ocr_text
    );

    // 2. 纯文本推理模型（如 deepseek-reasoner）：不传 image_url，自动降级把 OCR 文字拼入上下文
    let text_only_provider = AiProvider {
        id: "deepseek".into(),
        name: "DeepSeek".into(),
        base_url: "https://api.deepseek.com/v1".into(),
        api_key: "sk-test".into(),
        model: "deepseek-reasoner".into(),
        stream: true,
        protocol: "openai-completions".into(),
    };
    let mut text_images = Vec::new();
    let mut text_attachment =
        mochi_core::ai::attachments::prepare("帮我分析当前笔记里的报错图", &[], 0).unwrap();
    app.attach_auto_note_illustrations(&text_only_provider, &mut text_images, &mut text_attachment);
    assert!(
        text_images.is_empty(),
        "non-vision models must not receive image_url attachments"
    );
    assert!(text_attachment.content.contains("【笔记插图 OCR 文字感知"));
    assert!(text_attachment
        .content
        .to_ascii_lowercase()
        .contains("cuda out of memory"));
}
