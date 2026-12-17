//! 回放 smoke 测试：10 条左右 `DrawCmd`（中英文本、矩形、圆角、图标、裁剪、透明度）
//! → Skia CPU 光栅 → PNG。
//!
//! 运行：`cargo run -p inkcove-render --example replay_smoke`
//! 产物：`/tmp/inkcove-replay-smoke.png`

use inkcove_render::skia_replay::SkiaReplay;
use inkcove_render::ui::draw::{Align, DrawList, TextStyle};
use inkcove_render::ui::icons::Icon;
use inkcove_render::ui::layout::Rect;
use inkcove_render::ui::text::Emphasis;

fn main() -> anyhow::Result<()> {
    let width = 720.0f32;
    let height = 420.0f32;
    let dpi = 2.0f32;

    let mut list = DrawList::new();
    // 1) 页面卡片底板
    list.rounded_rect(
        Rect::new(24.0, 24.0, width - 24.0, height - 24.0),
        14.0,
        0xF8FAFC,
    );
    list.rounded_border(
        Rect::new(24.0, 24.0, width - 24.0, height - 24.0),
        14.0,
        0xCBD5E1,
    );
    // 2) 标题（中英混排）
    list.text(
        Rect::new(48.0, 48.0, width - 48.0, 84.0),
        "InkCove 回放 smoke：display list → Skia CPU → PNG",
        TextStyle::Title,
        0x0F172A,
    );
    // 3) 正文中文 + 强调
    list.text(
        Rect::new(48.0, 96.0, width - 48.0, 118.0),
        "中文正文：字体发现走 fontdb，成形走 rustybuzz，绘制走 draw_glyphs_at。",
        TextStyle::Document,
        0x334155,
    );
    list.text_run(
        Rect::new(48.0, 124.0, width - 48.0, 146.0),
        "强调：粗体 Bold、链接 link、行内代码 inline_code",
        TextStyle::Document,
        0x334155,
        Align::Leading,
        Emphasis::Bold,
    );
    // 4) 几何：圆 + 圆角按钮 + 线
    list.circle(width - 90.0, 96.0, 26.0, 0x2563EB);
    list.solid_button(Rect::new(48.0, 160.0, 220.0, 200.0), 20.0, 0x22C55E);
    list.text(
        Rect::new(64.0, 166.0, 204.0, 194.0),
        "SolidButton",
        TextStyle::Label,
        0x052E16,
    );
    list.line_seg((48.0, 214.0), (width - 48.0, 214.0), 0x94A3B8, 1.0);
    // 5) 图标（真 lucide 几何）
    list.icon(
        Rect::from_size(400.0, 160.0, 28.0, 28.0),
        Icon::SEARCH,
        0x0F172A,
    );
    list.icon(
        Rect::from_size(440.0, 160.0, 28.0, 28.0),
        Icon::CHECK,
        0x16A34A,
    );
    list.icon(
        Rect::from_size(480.0, 160.0, 28.0, 28.0),
        Icon::CHEVRON_RIGHT,
        0x0F172A,
    );
    list.icon(Rect::from_size(520.0, 160.0, 28.0, 28.0), Icon::X, 0xDC2626);
    // 6) 裁剪栈：超出裁剪区的文字/图形必须被裁掉
    let clip = Rect::new(48.0, 232.0, 360.0, 292.0);
    list.rect(clip, 0xEEF2FF);
    list.push_clip(clip);
    list.text(
        Rect::new(56.0, 240.0, 700.0, 264.0),
        "内层裁剪：这行文字超出裁剪框的部分应不可见（中英混排 clipped text）",
        TextStyle::Label,
        0x3730A3,
    );
    list.circle(340.0, 280.0, 24.0, 0x818CF8);
    list.pop_clip();
    // 7) 透明度层：整段（含文字）淡出
    let fade_start = list.len();
    list.rounded_rect(Rect::new(400.0, 232.0, width - 48.0, 292.0), 10.0, 0x111827);
    list.text(
        Rect::new(416.0, 240.0, width - 64.0, 288.0),
        "透明度 60% 浮层\n文字一起合成",
        TextStyle::Body16,
        0xF9FAFB,
    );
    list.fade_since(
        fade_start,
        Rect::new(400.0, 232.0, width - 48.0, 292.0),
        0.6,
    );
    // 8) Math（ratex 光栅 → BGRA 位图 → 绘制；失败自动占位）
    list.math(
        Rect::new(48.0, 312.0, 380.0, 352.0),
        "\\frac{\\partial L}{\\partial \\theta} = \\sum_i x_i",
        20.0,
        0x0F172A,
    );
    // 9) 图片：运行时产出一张 PNG 资产，验证 image_dimensions / from_encoded / 绘制
    let asset = "/tmp/inkcove-replay-smoke-asset.png";
    write_asset(asset)?;
    list.image(
        Rect::new(400.0, 312.0, 690.0, 392.0),
        asset,
        "smoke 测试图片",
    );
    list.text(
        Rect::new(48.0, 368.0, width - 48.0, 392.0),
        "Math 指令：ratex pixels_for → Skia Image::from_raster_data(BGRA8888/Premul) → draw_image_rect。",
        TextStyle::Caption,
        0x64748B,
    );
    anyhow::ensure!(list.finish().is_ok(), "DrawList 裁剪栈未配平");

    let mut replay = SkiaReplay::new()?;
    // 测量后端路径：shape() 返回与回放共享的成形结果。
    let shape = replay
        .shape("中文混排 Hello 406 行", TextStyle::Document, Emphasis::None)
        .ok_or_else(|| anyhow::anyhow!("测量成形返回 None"))?;
    anyhow::ensure!(
        shape.width > 0.0 && !shape.clusters.is_empty(),
        "测量成形结果为空"
    );
    println!(
        "[smoke] measurement shape width={:.2} clusters={}",
        shape.width,
        shape.clusters.len()
    );
    // 布局期图片尺寸查询（只解码，不进缓存）。
    let dimensions = replay.image_dimensions("/tmp/inkcove-replay-smoke-asset.png");
    anyhow::ensure!(
        dimensions == Some((200, 120)),
        "image_dimensions 返回 {dimensions:?}，期望 (200,120)"
    );
    println!("[smoke] image_dimensions = {dimensions:?}");
    let png = replay.replay_to_png(
        &list,
        (width * dpi).round() as u32,
        (height * dpi).round() as u32,
        dpi,
        0xFFFFFF,
    )?;
    let path = std::path::Path::new("/tmp/inkcove-replay-smoke.png");
    std::fs::write(path, &png)?;

    let image = skia_safe::Image::from_encoded(skia_safe::Data::new_copy(png.as_slice()))
        .ok_or_else(|| anyhow::anyhow!("PNG 无法解码"))?;
    println!(
        "[smoke] {} {}x{} bytes={} cmds={}",
        path.display(),
        image.width(),
        image.height(),
        png.len(),
        list.len(),
    );
    println!("[smoke] 字体链 = {:?}", replay.font_chain());
    println!(
        "[smoke] 未配平裁剪/透明度 = {:?}，stats = {:?}",
        replay.balance_stats(),
        replay.stats()
    );
    anyhow::ensure!(png.len() > 1024, "PNG 小于 1KB，疑似空白渲染");
    println!("[smoke] OK");
    Ok(())
}

/// 生成一张 200×120 的测试 PNG（渐变 + 圆），供 image_dimensions / Image 解码路径使用。
#[allow(deprecated)]
fn write_asset(path: &str) -> anyhow::Result<()> {
    use skia_safe::{surfaces, Color, Paint, Rect as SkRect};
    let mut surface = surfaces::raster_n32_premul((200, 120))
        .ok_or_else(|| anyhow::anyhow!("创建资产 surface 失败"))?;
    let canvas = surface.canvas();
    canvas.clear(Color::from_rgb(15, 23, 42));
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(Color::from_rgb(59, 130, 246));
    canvas.draw_circle((70.0, 60.0), 38.0, &paint);
    paint.set_color(Color::from_rgb(168, 85, 247));
    paint.set_alpha_f(0.6);
    canvas.draw_rect(SkRect::from_xywh(110.0, 30.0, 70.0, 60.0), &paint);
    let image = surface.image_snapshot();
    let png = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .ok_or_else(|| anyhow::anyhow!("资产 PNG 编码失败"))?;
    std::fs::write(path, png.as_bytes())?;
    Ok(())
}
