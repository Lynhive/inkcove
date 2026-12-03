use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::ai::permission::AiPermissionService;
use crate::ai::tools::{core::CoreToolExecutor, host::HeadlessHost, ToolArgs, ToolExecutor};
use crate::metadata_index::MetadataIndexService;
use crate::search::{SearchOptions, SearchService};

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x10, 0x08, 0x06, 0x00, 0x00, 0x00, 0x05, 0xd8, 0xd5,
    0x6b, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae,
    0x42, 0x60, 0x82,
];

#[test]
fn search_hits_third_screenshot_in_note_and_scanned_pdf_with_bounding_boxes() {
    let ws = crate::test_support::TempWorkspace::new("mochi-image-ocr-test-");
    let notes_dir = ws.join("课程笔记");
    let assets_dir = notes_dir.join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();

    std::fs::write(assets_dir.join("1.png"), TINY_PNG).unwrap();
    std::fs::write(assets_dir.join("2.png"), TINY_PNG).unwrap();
    let img3_path = assets_dir.join("3.png");
    std::fs::write(&img3_path, TINY_PNG).unwrap();

    let note_path = notes_dir.join("深度学习排错.md");
    let note_md = "\
# 深度学习排错记录

第一张白板图：
![](./assets/1.png)

第二张架构图：
![](./assets/2.png)

第三张终端报错截图：
![](./assets/3.png)
";
    std::fs::write(&note_path, note_md).unwrap();

    let pdf_path = notes_dir.join("Transformer讲义扫描版.pdf");
    std::fs::write(&pdf_path, b"%PDF-1.4 scanned stub").unwrap();

    let store = ImageOcrStore::open(&ws).unwrap();
    let (sz, mt) = file_size_and_mtime_ms(&img3_path).unwrap();
    let rel3 = workspace_rel_key(&ws, &img3_path).unwrap();
    assert!(store.needs_indexing(&rel3, sz, mt));

    store
        .upsert(
            &rel3,
            sz,
            mt,
            &OcrDocumentPayload {
                width: 800,
                height: 400,
                text: "RuntimeError: CUDA out of memory. Tried to allocate 2.00 GiB".into(),
                lines: vec![OcrLineRecord {
                    text: "RuntimeError: CUDA out of memory.".into(),
                    rect: OcrNormBox {
                        x: 0.08,
                        y: 0.35,
                        w: 0.72,
                        h: 0.09,
                    },
                    words: vec![
                        OcrWordBox {
                            text: "RuntimeError:".into(),
                            rect: OcrNormBox {
                                x: 0.08,
                                y: 0.35,
                                w: 0.22,
                                h: 0.09,
                            },
                        },
                        OcrWordBox {
                            text: "CUDA".into(),
                            rect: OcrNormBox {
                                x: 0.32,
                                y: 0.35,
                                w: 0.10,
                                h: 0.09,
                            },
                        },
                        OcrWordBox {
                            text: "out".into(),
                            rect: OcrNormBox {
                                x: 0.44,
                                y: 0.35,
                                w: 0.07,
                                h: 0.09,
                            },
                        },
                        OcrWordBox {
                            text: "of".into(),
                            rect: OcrNormBox {
                                x: 0.53,
                                y: 0.35,
                                w: 0.05,
                                h: 0.09,
                            },
                        },
                        OcrWordBox {
                            text: "memory.".into(),
                            rect: OcrNormBox {
                                x: 0.60,
                                y: 0.35,
                                w: 0.16,
                                h: 0.09,
                            },
                        },
                    ],
                }],
            },
        )
        .unwrap();
    assert!(!store.needs_indexing(&rel3, sz, mt));

    // Index page 2 of the scanned PDF
    let (pdf_sz, pdf_mt) = file_size_and_mtime_ms(&pdf_path).unwrap();
    let pdf_key = pdf_page_rel_key(&ws, &pdf_path, 1).unwrap();
    store
        .upsert(
            &pdf_key,
            pdf_sz,
            pdf_mt,
            &OcrDocumentPayload {
                width: 1200,
                height: 1600,
                text: "多头自注意力矩阵缩放点积推导".into(),
                lines: vec![OcrLineRecord {
                    text: "多头自注意力矩阵缩放点积推导".into(),
                    rect: OcrNormBox {
                        x: 0.15,
                        y: 0.22,
                        w: 0.60,
                        h: 0.05,
                    },
                    words: vec![OcrWordBox {
                        text: "多头自注意力矩阵缩放点积推导".into(),
                        rect: OcrNormBox {
                            x: 0.15,
                            y: 0.22,
                            w: 0.60,
                            h: 0.05,
                        },
                    }],
                }],
            },
        )
        .unwrap();
    drop(store);

    let index = Arc::new(MetadataIndexService::new(&ws));
    index.open().unwrap();
    let search = SearchService::new(&ws, index);

    // 1. 搜索 `CUDA out of memory`：命中《深度学习排错.md》内的第 3 张截图。
    let res = search.search("CUDA memory", &SearchOptions::default());
    assert_eq!(res.groups.len(), 1);
    let hit = &res.groups[0].matches[0];
    assert!(
        hit.content
            .contains("命中《深度学习排错.md》第 3 张截图内的文字："),
        "actual content: {}",
        hit.content
    );
    let loc = hit.image_ocr_location.as_ref().expect("image_ocr_location");
    assert_eq!(loc.ordinal, 3);
    assert_eq!(loc.note_line, 10);
    assert!(!loc.is_pdf_page);
    assert!(!loc.boxes.is_empty());
    assert!(loc.boxes[0].x >= 0.30 && loc.boxes[0].x <= 0.35);

    // 2. 搜索 `注意力矩阵`：命中《Transformer讲义扫描版.pdf》第 2 页及插值后的中文词框坐标。
    let pdf_res = search.search("注意力矩阵", &SearchOptions::default());
    assert_eq!(pdf_res.groups.len(), 1);
    let pdf_hit = &pdf_res.groups[0].matches[0];
    assert!(
        pdf_hit
            .content
            .contains("命中《Transformer讲义扫描版.pdf》第 2 页扫描内的文字："),
        "actual pdf content: {}",
        pdf_hit.content
    );
    let pdf_loc = pdf_hit.image_ocr_location.as_ref().unwrap();
    assert!(pdf_loc.is_pdf_page);
    assert_eq!(pdf_loc.ordinal, 2);
    assert_eq!(pdf_loc.boxes.len(), 1);
    assert!(pdf_loc.boxes[0].x > 0.15 && pdf_loc.boxes[0].w < 0.60);
}

#[test]
fn file_read_lists_embedded_images_and_image_inspect_returns_vision_payload() {
    let ws = crate::test_support::TempWorkspace::new("mochi-image-inspect-");
    let assets_dir = ws.join("设计").join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();
    let img_path = assets_dir.join("fsm.png");
    std::fs::write(&img_path, TINY_PNG).unwrap();

    let note_path = ws.join("设计").join("状态机草图.md");
    std::fs::write(
        &note_path,
        "# 状态机草图\n\n手绘转换关系如下：\n\n![状态机](./assets/fsm.png)\n",
    )
    .unwrap();

    let store = ImageOcrStore::open(&ws).unwrap();
    let rk = workspace_rel_key(&ws, &img_path).unwrap();
    let (sz, mt) = file_size_and_mtime_ms(&img_path).unwrap();
    store
        .upsert(
            &rk,
            sz,
            mt,
            &OcrDocumentPayload {
                width: 32,
                height: 16,
                text: "Idle -> Connecting -> Ready -> Closed".into(),
                lines: Vec::new(),
            },
        )
        .unwrap();
    drop(store);

    let host = Arc::new(HeadlessHost::new(&ws));
    let _ = AiPermissionService::new(&ws);
    let exec = CoreToolExecutor::new(host);

    let read_out = exec
        .call(
            "file_read",
            &ToolArgs::from_value(json!({ "path": "设计/状态机草图.md" })),
        )
        .unwrap();
    let imgs = read_out["embeddedImages"].as_array().unwrap();
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0]["index"], 1);
    assert_eq!(imgs[0]["ocrText"], "Idle -> Connecting -> Ready -> Closed");
    assert!(read_out["visionHint"]
        .as_str()
        .unwrap()
        .contains("image_inspect"));

    let inspect_out = exec
        .call(
            "image_inspect",
            &ToolArgs::from_value(json!({
                "notePath": "设计/状态机草图.md",
                "imageIndex": 1
            })),
        )
        .unwrap();
    assert_eq!(inspect_out["width"], 32);
    assert_eq!(inspect_out["height"], 16);
    assert_eq!(
        inspect_out["ocrText"],
        "Idle -> Connecting -> Ready -> Closed"
    );
    let vision_arr = inspect_out["_visionImages"].as_array().unwrap();
    assert_eq!(vision_arr.len(), 1);
    assert!(vision_arr[0]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
}
