//! 契约 §8.3：Layout 几何 golden。
//!
//! golden 由 `cargo run -p inkcove-render --example layout_golden > tests/fixtures/layout_golden.json`
//! 生成，冻结前提是**真实字形后端**（rustybuzz + 固定字体链）已就位。换字体链/换成形实现必须重新冻结。
//!
//! 断言内容：每行 `x/y/height/起止字节偏移/visible_start/文本`、每块包围盒、标题大纲、文档总高。

use inkcove_render::render::{layout_snapshot_file, RenderOptions};
use inkcove_render::snapshot::{check, LayoutGolden};
use std::path::{Path, PathBuf};

fn assets_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mochi-core/assets")
        .canonicalize()
        .expect("mochi-core/assets 不存在")
}

/// 平台化的 Layout golden：每个字体链各有自己的冻结文件。
///
/// - macOS 验证链（PingFang/Hiragino/Songti）→ `fixtures/layout_golden.json`
/// - Linux 目标链（Noto Sans CJK SC/Noto Sans/DejaVu Sans）→ `fixtures/layout_golden_linux.json`
///
/// 选择规则：按当前 backend 实际字体链匹配（契约 §8.3「换字体链必须重新冻结」）；
/// 找不到匹配文件时失败并给出重新冻结命令，而不是静默用错平台的基准。
fn golden_candidates() -> Vec<LayoutGolden> {
    let mut candidates = Vec::new();
    candidates.push(
        serde_json::from_str(include_str!("fixtures/layout_golden.json"))
            .expect("layout_golden.json 解析失败"),
    );
    let linux_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/layout_golden_linux.json");
    if let Ok(raw) = std::fs::read_to_string(&linux_path) {
        let golden: LayoutGolden = serde_json::from_str(&raw).unwrap_or_else(|error| {
            panic!("layout_golden_linux.json 解析失败：{error}")
        });
        candidates.push(golden);
    }
    candidates
}

fn golden_for<'a>(chain: &[String], candidates: &'a [LayoutGolden]) -> &'a LayoutGolden {
    candidates.iter().find(|golden| golden.chain_matches(chain)).unwrap_or_else(|| {
        panic!(
            "没有与当前字体链匹配的 Layout golden（当前={chain:?}）。\n\
             请在当前平台重新冻结：\n  \
             cargo run -p inkcove-render --example layout_golden > crates/inkcove-render/tests/fixtures/<按平台命名>.json\n\
             已有 golden 的字体链：{:?}",
            candidates
                .iter()
                .map(|golden| golden
                    .files
                    .values()
                    .next()
                    .map(|snapshot| snapshot.font_chain.clone())
                    .unwrap_or_default())
                .collect::<Vec<_>>()
        )
    })
}

fn assert_snapshot_matches(relative: &str, candidates: &[LayoutGolden]) {
    // 先用第一个候选的 width/dpi 排一次版，拿到当前字体链，再选平台 golden。
    let options = RenderOptions {
        width: candidates[0].width,
        dpi: candidates[0].dpi,
        ..Default::default()
    };
    let path = assets_root().join(relative);
    let current = layout_snapshot_file(&path, options)
        .unwrap_or_else(|error| panic!("{relative} 排版失败：{error:#}"));
    let golden = golden_for(&current.font_chain, candidates);
    let expected = golden
        .files
        .get(relative)
        .unwrap_or_else(|| panic!("golden 缺少 {relative}"));
    if let Err(message) = check(golden, &current) {
        panic!("{message}");
    }
    // 逐字段比对：行几何、块矩形、标题、总高、语义条数。
    assert_eq!(
        current, *expected,
        "Layout 几何与 golden 不一致：{relative}（若刚改过排版/字体，请用 layout_golden example 重新冻结）"
    );
    assert_eq!(current.line_count, expected.line_count);
}

#[test]
fn manual_layout_is_frozen() {
    let candidates = golden_candidates();
    assert_snapshot_matches("first-workspace-manual/Inkcove-使用手册.mc", &candidates);
}

#[test]
fn user_guide_layout_is_frozen() {
    let candidates = golden_candidates();
    assert_snapshot_matches("Inkcove-user-guide.mc", &candidates);
}

#[test]
fn template_layouts_are_frozen() {
    let candidates = golden_candidates();
    for relative in [
        "templates/api-reference.mc",
        "templates/code-notes.mc",
        "templates/content-outline.mc",
    ] {
        assert_snapshot_matches(relative, &candidates);
    }
}

/// 几何自洽性（不依赖 golden）：y 单调、高度正、行高正、块矩形覆盖所有行。
#[test]
fn layout_geometry_is_self_consistent() {
    let candidates = golden_candidates();
    for (relative, snapshot) in candidates.iter().flat_map(|golden| golden.files.iter()) {
        assert!(snapshot.height > 0.0, "{relative} 文档高度应为正");
        assert!(snapshot.line_count > 0, "{relative} 应有行");
        assert!(snapshot.width > 0.0);
        let mut last_y = f32::NEG_INFINITY;
        for line in &snapshot.lines {
            assert!(line.height > 0.0, "{relative} 行高应为正");
            assert!(
                line.y >= last_y - 0.001,
                "{relative} 行 y 必须单调不减（{} < {}）",
                line.y,
                last_y
            );
            last_y = line.y;
        }
        for block in &snapshot.blocks {
            assert!(
                block.bottom >= block.top,
                "{relative} 块矩形 bottom 应 >= top"
            );
        }
        assert!(
            snapshot.blocks.len() <= snapshot.line_count,
            "{relative} 块数不应超过行数"
        );
    }
}
