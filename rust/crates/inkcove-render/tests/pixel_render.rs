//! 契约 §8.4：像素自回归——同一输入两次渲染逐像素比对，容差 0。
//!
//! 只做「不跨后端、不跨机器」的比较：同一次进程内、同一字体链、同一后端连渲两次，
//! 两次的 PNG 字节必须完全相等（PNG 编码器确定性 + 光栅确定性的联合断言；字节相等强于逐像素相等）。
//!
//! 不用发布用 `.webp` 截图当 golden（契约 §9 禁止）。

use inkcove_render::render::{render_markdown, render_file, RenderOptions};
use std::path::{Path, PathBuf};

fn assets_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mochi-core/assets")
        .canonicalize()
        .expect("mochi-core/assets 不存在")
}

fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "不是 PNG");
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    (width, height)
}

#[test]
fn same_input_renders_identical_pixels_twice() {
    let path = assets_root().join("templates/api-reference.mc");
    let options = RenderOptions {
        width: 520.0,
        dpi: 1.0,
        ..Default::default()
    };
    let first = render_file(&path, options.clone()).expect("第一次渲染失败");
    let second = render_file(&path, options.clone()).expect("第二次渲染失败");
    assert!(first.png.len() > 1024, "PNG 应大于 1 KB");
    assert_eq!(
        first.png, second.png,
        "同一输入两次渲染的 PNG 字节不一致（回放/缓存存在非确定性）"
    );
    let (width, height) = png_size(&first.png);
    assert_eq!(width, 520, "dpi=1 时输出像素宽 == 逻辑宽");
    assert!(height > 0);
    assert_eq!((first.width_px, first.height_px), (width, height));
}

#[test]
fn dpi_scales_output_pixels_not_layout() {
    let path = assets_root().join("templates/code-notes.mc");
    let base = RenderOptions {
        width: 480.0,
        dpi: 1.0,
        ..Default::default()
    };
    let one = render_file(&path, base.clone()).expect("dpi=1 渲染失败");
    let two = render_file(
        &path,
        RenderOptions {
            dpi: 2.0,
            ..base
        },
    )
    .expect("dpi=2 渲染失败");
    assert_eq!(png_size(&one.png).0, 480);
    assert_eq!(png_size(&two.png).0, 960);
    // 布局高度与 dpi 无关；像素高按 dpi 放大（允许 1px 取整）。
    assert_eq!(one.layout_height, two.layout_height);
    assert!(
        (two.height_px as f32 - one.height_px as f32 * 2.0).abs() <= 2.0,
        "dpi=2 的像素高应约为 dpi=1 的两倍（{} vs {}）",
        two.height_px,
        one.height_px
    );
}

/// M2 判据本身（契约 §7）：`render <手册> --out ... --width 760 --dpi 2`
/// 退出码 0（本测试直接调库；CLI 的退出码在 05 的「实际执行记录」里另有实测）。
#[test]
fn manual_m2_dimensions() {
    let path = assets_root().join("first-workspace-manual/Inkcove-使用手册.mc");
    let options = RenderOptions {
        width: 760.0,
        dpi: 2.0,
        ..Default::default()
    };
    let output = render_file(&path, options).expect("手册渲染失败");
    let (width, height) = png_size(&output.png);
    assert_eq!(width, 1520, "M2：round(760×2) == 1520");
    assert!(height > 0, "M2：高 > 0");
    assert!(output.png.len() > 1024, "M2：文件 > 1 KB");
    // 语义/尺寸之外再确认 19 张插图在布局里出现（图片解码走 WebP 兜底）。
    assert_eq!(output.stats.images, 19);
}

/// 空文档也要能出图（防御性回归：布局高度按 1px、不 panic）。
#[test]
fn empty_and_tiny_documents_render() {
    for source in ["", "# 标题\n", "正文"] {
        let output = render_markdown(source, &RenderOptions::default()).expect("空/短文档渲染失败");
        assert!(output.png.len() > 64);
        assert!(output.width_px > 0 && output.height_px > 0);
    }
}
