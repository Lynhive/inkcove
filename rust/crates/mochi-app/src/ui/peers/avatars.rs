//! 非文字预设插画头像渲染器（Preset Illustrated Portrait & Mascot Avatars）：
//! 提供十款预设插画头像，也支持从本地图片加载头像。

use std::path::Path;

use crate::ui::draw::DrawList;
use crate::ui::layout::Rect;
use crate::ui::theme::{self, Palette};

/// 绘制角色、会话或用户本人的非文字插画头像（若传入 `"custom:<路径>"` 则直接渲染真实本地图片）。
pub fn paint_illustrated_avatar(
    list: &mut DrawList,
    rect: Rect,
    avatar_preset: &str,
    accent: u32,
    online_dot: Option<bool>,
    p: &Palette,
) {
    if rect.width() < 8.0 || rect.height() < 8.0 {
        return;
    }
    let w = rect.width();
    let h = rect.height();
    let cx = rect.left + w * 0.5;
    let cy = rect.top + h * 0.5;
    let s = w.min(h);
    let radius = (s * 0.17).clamp(5.0, 9.0);

    // 1. 支持自定义本地图片头像
    let custom_path = avatar_preset
        .strip_prefix("custom:")
        .unwrap_or(avatar_preset)
        .trim();
    if (avatar_preset.starts_with("custom:") || custom_path.contains(['/', '\\']))
        && Path::new(custom_path).is_file()
    {
        list.rounded_rect(rect, radius, p.surface_elevated);
        list.push_clip(rect);
        list.image(rect, custom_path, "avatar");
        list.pop_clip();
        list.rounded_border(rect, radius, theme::mix(p.foreground, p.border, 0.14));
        paint_online_dot(list, rect, online_dot, p);
        return;
    }

    // 2. 10 款低饱和度工作室风扁平插画肖像 + 用户本人肖像 + 群组双人肖像
    let key = avatar_preset.trim();
    let bg = match key {
        "study_headphones" => 0xDCE7F7,
        "glasses_cool" => 0xEAE4F7,
        "hoodie_nightowl" => 0x1E293B,
        "beanie_sunny" => 0xFBF2E1,
        "cat_orange" => 0xFBEBD9,
        "shiba_deskmate" => 0xF9F2DA,
        "panda_coffee" => 0xE7EDF2,
        "rabbit_earphone" => 0xFBE9F0,
        "astronaut_pixel" => 0x1E2242,
        "cap_sporty" => 0xDFF2EE,
        "user_self" => theme::mix(p.accent, 0xE4ECF7, 0.24),
        "group_squad" => 0xE3E8F8,
        _ => theme::mix(accent, 0xE6ECF5, 0.18),
    };

    list.rounded_rect(rect, radius, bg);
    list.push_clip(rect);

    match key {
        "cat_orange" => paint_orange_cat(list, cx, cy, s),
        "shiba_deskmate" => paint_shiba(list, cx, cy, s),
        "panda_coffee" => paint_panda(list, cx, cy, s),
        "rabbit_earphone" => paint_rabbit(list, cx, cy, s),
        "astronaut_pixel" => paint_astronaut(list, cx, cy, s),
        "glasses_cool" => paint_glasses_girl(list, cx, cy, s),
        "hoodie_nightowl" => paint_hoodie_geek(list, cx, cy, s),
        "beanie_sunny" => paint_beanie_youth(list, cx, cy, s),
        "cap_sporty" => paint_cap_boy(list, cx, cy, s),
        "group_squad" => paint_group_duo(list, cx, cy, s),
        "user_self" => paint_user_portrait(list, cx, cy, s, p),
        _ => paint_headphone_student(list, cx, cy, s),
    }

    list.pop_clip();
    let border_col = if theme::is_dark(p) {
        theme::mix(0xFFFFFF, bg, 0.16)
    } else {
        theme::mix(p.foreground, bg, 0.12)
    };
    list.rounded_border(rect, radius, border_col);
    paint_online_dot(list, rect, online_dot, p);
}

fn paint_online_dot(list: &mut DrawList, rect: Rect, online_dot: Option<bool>, p: &Palette) {
    if let Some(awake) = online_dot {
        let dot_r = (rect.width() * 0.10).clamp(3.6, 4.8);
        let dx = rect.right - 2.5;
        let dy = rect.bottom - 2.5;
        list.circle(dx, dy, dot_r + 1.6, p.surface_elevated);
        list.circle(dx, dy, dot_r, if awake { 0x16A34A } else { p.muted });
    }
}

/// 根据头像尺寸绘制肩部的圆角轮廓。
fn paint_shoulders(list: &mut DrawList, cx: f32, cy: f32, s: f32, color: u32) {
    let w = s * 0.56;
    let h = s * 0.28;
    list.rounded_rect(
        Rect::from_size(cx - w * 0.5, cy + s * 0.16, w, h),
        h * 0.48,
        color,
    );
}

fn paint_headphone_student(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    // 柔和光晕圆盘
    list.circle(cx, cy - s * 0.04, s * 0.40, 0xC8DAFA);
    // 沉静靛蓝卫衣肩膀与浅白内领
    paint_shoulders(list, cx, cy, s, 0x35588A);
    list.circle(cx, cy + s * 0.21, s * 0.10, 0xF8FAFC);
    // 颈部微影
    list.rounded_rect(
        Rect::from_size(cx - s * 0.06, cy + s * 0.10, s * 0.12, s * 0.12),
        s * 0.04,
        0xE9C6A8,
    );
    // 哑光耳机头梁弧线
    list.shape_border(
        Rect::from_size(cx - s * 0.29, cy - s * 0.35, s * 0.58, s * 0.52),
        true,
        (s * 0.055).max(1.8),
        0x475569,
    );
    // 后发轮廓与自然暖色脸庞
    list.circle(cx, cy - s * 0.07, s * 0.23, 0x263042);
    list.circle(cx, cy - s * 0.02, s * 0.195, 0xF8E0CA);
    // 柔和碎刘海
    list.circle(cx - s * 0.07, cy - s * 0.185, s * 0.125, 0x263042);
    list.circle(cx + s * 0.085, cy - s * 0.175, s * 0.11, 0x263042);
    // 左右耳机耳罩（质感白 + 灰耳垫）
    list.rounded_rect(
        Rect::from_size(cx - s * 0.305, cy - s * 0.10, s * 0.095, s * 0.17),
        s * 0.04,
        0xF8FAFC,
    );
    list.rounded_rect(
        Rect::from_size(cx - s * 0.235, cy - s * 0.085, s * 0.035, s * 0.14),
        s * 0.015,
        0x94A3B8,
    );
    list.rounded_rect(
        Rect::from_size(cx + s * 0.21, cy - s * 0.10, s * 0.095, s * 0.17),
        s * 0.04,
        0xF8FAFC,
    );
    list.rounded_rect(
        Rect::from_size(cx + s * 0.20, cy - s * 0.085, s * 0.035, s * 0.14),
        s * 0.015,
        0x94A3B8,
    );
    paint_human_eyes_and_smile(list, cx, cy - s * 0.01, s);
}

fn paint_glasses_girl(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx, cy - s * 0.04, s * 0.39, 0xDCD3F2);
    // 柔顺短发后轮廓
    list.circle(cx, cy - s * 0.06, s * 0.26, 0x2D2645);
    list.rounded_rect(
        Rect::from_size(cx - s * 0.26, cy - s * 0.08, s * 0.52, s * 0.32),
        s * 0.10,
        0x2D2645,
    );
    // 灰紫针织毛衣与颈部
    paint_shoulders(list, cx, cy, s, 0x6F5E9C);
    list.rounded_rect(
        Rect::from_size(cx - s * 0.055, cy + s * 0.11, s * 0.11, s * 0.11),
        s * 0.04,
        0xEBC9AE,
    );
    // 脸庞与齐刘海
    list.circle(cx, cy - s * 0.02, s * 0.19, 0xFCE5D2);
    list.circle(cx, cy - s * 0.175, s * 0.165, 0x2D2645);
    // 细框眼镜与轻盈镜面反光
    let gl = Rect::from_size(cx - s * 0.16, cy - s * 0.065, s * 0.13, s * 0.095);
    let gr = Rect::from_size(cx + s * 0.03, cy - s * 0.065, s * 0.13, s * 0.095);
    list.rounded_rect_alpha(gl, s * 0.02, 0xFFFFFF, 0.45);
    list.rounded_rect_alpha(gr, s * 0.02, 0xFFFFFF, 0.45);
    list.shape_border(gl, false, (s * 0.028).max(1.2), 0x334155);
    list.shape_border(gr, false, (s * 0.028).max(1.2), 0x334155);
    list.hline(gl.right, gr.left, cy - s * 0.02, 0x334155);
    list.circle(cx - s * 0.095, cy - s * 0.015, s * 0.022, 0x1E293B);
    list.circle(cx + s * 0.095, cy - s * 0.015, s * 0.022, 0x1E293B);
    // 淡淡腮红与温和唇线
    list.circle(cx - s * 0.11, cy + s * 0.055, s * 0.026, 0xF3B7B2);
    list.circle(cx + s * 0.11, cy + s * 0.055, s * 0.026, 0xF3B7B2);
    list.polyline(
        vec![
            (cx - s * 0.035, cy + s * 0.08),
            (cx, cy + s * 0.095),
            (cx + s * 0.035, cy + s * 0.08),
        ],
        0xB85C69,
        (s * 0.022).max(1.1),
    );
}

fn paint_hoodie_geek(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    // 暗夜冷青光晕
    list.circle(cx, cy - s * 0.02, s * 0.39, 0x243447);
    // 深青绿大兜帽与肩部
    list.circle(cx, cy - s * 0.01, s * 0.31, 0x266B68);
    paint_shoulders(list, cx, cy, s, 0x1F5A58);
    // 兜帽内暗影与脸部
    list.circle(cx, cy - s * 0.015, s * 0.22, 0x163E3D);
    list.circle(cx, cy - s * 0.005, s * 0.175, 0xF6DEC5);
    // 屏幕冷光反光镜片
    let gl = Rect::from_size(cx - s * 0.145, cy - s * 0.055, s * 0.12, s * 0.075);
    let gr = Rect::from_size(cx + s * 0.025, cy - s * 0.055, s * 0.12, s * 0.075);
    list.rounded_rect(gl, s * 0.02, 0x7DD3FC);
    list.rounded_rect(gr, s * 0.02, 0x7DD3FC);
    list.shape_border(gl, false, (s * 0.024).max(1.1), 0x0F172A);
    list.shape_border(gr, false, (s * 0.024).max(1.1), 0x0F172A);
    list.hline(gl.right, gr.left, cy - s * 0.018, 0x94A3B8);
    // 卫衣抽绳
    list.polyline(
        vec![
            (cx - s * 0.07, cy + s * 0.19),
            (cx - s * 0.07, cy + s * 0.34),
        ],
        0xE2E8F0,
        (s * 0.026).max(1.1),
    );
    list.polyline(
        vec![
            (cx + s * 0.07, cy + s * 0.19),
            (cx + s * 0.07, cy + s * 0.34),
        ],
        0xE2E8F0,
        (s * 0.026).max(1.1),
    );
}

fn paint_beanie_youth(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx, cy - s * 0.03, s * 0.39, 0xF4E3C5);
    // 鼠尾草绿外套与领口
    paint_shoulders(list, cx, cy, s, 0x3F7A63);
    list.circle(cx, cy + s * 0.21, s * 0.095, 0xFAF8F5);
    // 脸庞
    list.circle(cx, cy + s * 0.01, s * 0.19, 0xF9DFC7);
    // 陶土橙针织冷帽与翻边
    list.circle(cx, cy - s * 0.135, s * 0.20, 0xD46842);
    list.rounded_rect(
        Rect::from_size(cx - s * 0.215, cy - s * 0.155, s * 0.43, s * 0.10),
        s * 0.04,
        0xE47E58,
    );
    paint_human_eyes_and_smile(list, cx, cy + s * 0.02, s);
}

fn paint_cap_boy(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx, cy - s * 0.03, s * 0.39, 0xCBE7E2);
    paint_shoulders(list, cx, cy, s, 0x356B9A);
    list.circle(cx, cy + s * 0.21, s * 0.09, 0xF8FAFC);
    list.circle(cx, cy + s * 0.005, s * 0.19, 0xF8DEC6);
    // 反戴棒球帽与帽檐
    list.rounded_rect(
        Rect::from_size(cx + s * 0.08, cy - s * 0.145, s * 0.22, s * 0.065),
        s * 0.03,
        0x23456D,
    );
    list.circle(cx, cy - s * 0.14, s * 0.19, 0x315F91);
    list.rounded_rect(
        Rect::from_size(cx - s * 0.195, cy - s * 0.165, s * 0.39, s * 0.08),
        s * 0.03,
        0x315F91,
    );
    paint_human_eyes_and_smile(list, cx, cy + s * 0.02, s);
}

fn paint_orange_cat(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx, cy, s * 0.39, 0xF6DEC2);
    // 双猫耳
    list.polyline(
        vec![
            (cx - s * 0.22, cy - s * 0.06),
            (cx - s * 0.24, cy - s * 0.30),
            (cx - s * 0.06, cy - s * 0.17),
        ],
        0xE38B47,
        (s * 0.085).max(2.6),
    );
    list.polyline(
        vec![
            (cx + s * 0.22, cy - s * 0.06),
            (cx + s * 0.24, cy - s * 0.30),
            (cx + s * 0.06, cy - s * 0.17),
        ],
        0xE38B47,
        (s * 0.085).max(2.6),
    );
    // 橘猫圆脸与奶油下巴
    list.circle(cx, cy + s * 0.04, s * 0.26, 0xEB9852);
    list.circle(cx, cy + s * 0.115, s * 0.15, 0xFFF8F0);
    // 额头虎斑纹
    for dx in [-0.055f32, 0.0, 0.055] {
        list.rounded_rect(
            Rect::from_size(cx + s * dx - s * 0.013, cy - s * 0.19, s * 0.026, s * 0.08),
            s * 0.012,
            0xB85D22,
        );
    }
    // 亮晶晶猫眼
    list.circle(cx - s * 0.095, cy + s * 0.01, s * 0.038, 0x1F2937);
    list.circle(cx + s * 0.095, cy + s * 0.01, s * 0.038, 0x1F2937);
    list.circle(cx - s * 0.105, cy - s * 0.003, s * 0.012, 0xFFFFFF);
    list.circle(cx + s * 0.085, cy - s * 0.003, s * 0.012, 0xFFFFFF);
    // 粉鼻头与猫嘴
    list.circle(cx, cy + s * 0.068, s * 0.024, 0xE87A90);
    list.polyline(
        vec![
            (cx - s * 0.055, cy + s * 0.115),
            (cx, cy + s * 0.088),
            (cx + s * 0.055, cy + s * 0.115),
        ],
        0x7C3819,
        (s * 0.024).max(1.1),
    );
}

fn paint_shiba(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx, cy, s * 0.39, 0xF2E5BE);
    list.polyline(
        vec![
            (cx - s * 0.21, cy - s * 0.06),
            (cx - s * 0.23, cy - s * 0.29),
            (cx - s * 0.07, cy - s * 0.17),
        ],
        0xC88435,
        (s * 0.085).max(2.6),
    );
    list.polyline(
        vec![
            (cx + s * 0.21, cy - s * 0.06),
            (cx + s * 0.23, cy - s * 0.29),
            (cx + s * 0.07, cy - s * 0.17),
        ],
        0xC88435,
        (s * 0.085).max(2.6),
    );
    list.circle(cx, cy + s * 0.04, s * 0.26, 0xDFA04A);
    list.circle(cx - s * 0.095, cy + s * 0.115, s * 0.125, 0xFFFDF8);
    list.circle(cx + s * 0.095, cy + s * 0.115, s * 0.125, 0xFFFDF8);
    list.circle(cx - s * 0.088, cy - s * 0.075, s * 0.022, 0xFFFDF8);
    list.circle(cx + s * 0.088, cy - s * 0.075, s * 0.022, 0xFFFDF8);
    list.circle(cx - s * 0.095, cy + s * 0.01, s * 0.032, 0x1F2937);
    list.circle(cx + s * 0.095, cy + s * 0.01, s * 0.032, 0x1F2937);
    list.circle(cx, cy + s * 0.075, s * 0.03, 0x1F2937);
    list.rounded_rect(
        Rect::from_size(cx - s * 0.028, cy + s * 0.115, s * 0.056, s * 0.062),
        s * 0.026,
        0xEC7A90,
    );
}

fn paint_panda(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx, cy, s * 0.39, 0xD7E1EA);
    list.circle(cx - s * 0.19, cy - s * 0.19, s * 0.095, 0x252D3A);
    list.circle(cx + s * 0.19, cy - s * 0.19, s * 0.095, 0x252D3A);
    paint_shoulders(list, cx, cy, s, 0x252D3A);
    list.circle(cx, cy + s * 0.02, s * 0.25, 0xFFFFFF);
    list.circle(cx - s * 0.095, cy + s * 0.01, s * 0.066, 0x2D3748);
    list.circle(cx + s * 0.095, cy + s * 0.01, s * 0.066, 0x2D3748);
    list.circle(cx - s * 0.09, cy + s * 0.004, s * 0.02, 0xFFFFFF);
    list.circle(cx + s * 0.09, cy + s * 0.004, s * 0.02, 0xFFFFFF);
    list.circle(cx, cy + s * 0.085, s * 0.028, 0x1F2937);
    list.circle(cx - s * 0.135, cy + s * 0.09, s * 0.026, 0xF6C7CC);
    list.circle(cx + s * 0.135, cy + s * 0.09, s * 0.026, 0xF6C7CC);
}

fn paint_rabbit(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx, cy, s * 0.39, 0xF6D9E5);
    list.rounded_rect(
        Rect::from_size(cx - s * 0.29, cy - s * 0.12, s * 0.11, s * 0.30),
        s * 0.055,
        0xFFFFFF,
    );
    list.rounded_rect(
        Rect::from_size(cx + s * 0.18, cy - s * 0.12, s * 0.11, s * 0.30),
        s * 0.055,
        0xFFFFFF,
    );
    list.circle(cx, cy + s * 0.04, s * 0.23, 0xFFFFFF);
    list.circle(cx - s * 0.12, cy + s * 0.08, s * 0.036, 0xF8C5DA);
    list.circle(cx + s * 0.12, cy + s * 0.08, s * 0.036, 0xF8C5DA);
    list.circle(cx - s * 0.085, cy + s * 0.02, s * 0.03, 0x9D2F59);
    list.circle(cx + s * 0.085, cy + s * 0.02, s * 0.03, 0x9D2F59);
    list.circle(cx - s * 0.092, cy + s * 0.012, s * 0.01, 0xFFFFFF);
    list.circle(cx + s * 0.078, cy + s * 0.012, s * 0.01, 0xFFFFFF);
    list.circle(cx, cy + s * 0.078, s * 0.02, 0xE87A9E);
}

fn paint_astronaut(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx - s * 0.30, cy - s * 0.28, s * 0.02, 0xFDE68A);
    list.circle(cx + s * 0.32, cy - s * 0.22, s * 0.016, 0xE2E8F0);
    list.circle(cx + s * 0.26, cy - s * 0.31, s * 0.012, 0x93C5FD);
    paint_shoulders(list, cx, cy, s, 0xCBD5E1);
    list.circle(cx, cy - s * 0.01, s * 0.25, 0xF1F5F9);
    let visor = Rect::from_size(cx - s * 0.18, cy - s * 0.11, s * 0.36, s * 0.21);
    list.rounded_rect(visor, s * 0.08, 0x1D6F9B);
    list.rounded_rect_alpha(
        Rect::from_size(
            visor.left + s * 0.04,
            visor.top + s * 0.03,
            s * 0.11,
            s * 0.045,
        ),
        s * 0.02,
        0xFFFFFF,
        0.65,
    );
}

fn paint_user_portrait(list: &mut DrawList, cx: f32, cy: f32, s: f32, p: &Palette) {
    let shirt = theme::mix(p.accent, 0x334155, 0.52);
    paint_shoulders(list, cx, cy, s, shirt);
    list.circle(cx, cy + s * 0.21, s * 0.09, 0xF8FAFC);
    list.circle(cx, cy - s * 0.05, s * 0.21, 0x263042);
    list.circle(cx, cy - s * 0.01, s * 0.18, 0xF8E0CA);
    list.circle(cx, cy - s * 0.165, s * 0.145, 0x263042);
    paint_human_eyes_and_smile(list, cx, cy, s);
}

fn paint_group_duo(list: &mut DrawList, cx: f32, cy: f32, s: f32) {
    list.circle(cx - s * 0.12, cy - s * 0.05, s * 0.14, 0x6B8CC7);
    list.circle(cx - s * 0.14, cy + s * 0.30, s * 0.24, 0x4E72B3);
    list.circle(cx + s * 0.13, cy - s * 0.02, s * 0.14, 0xE39B62);
    list.circle(cx + s * 0.15, cy + s * 0.32, s * 0.24, 0xD68246);
}

fn paint_human_eyes_and_smile(list: &mut DrawList, cx: f32, ey: f32, s: f32) {
    list.circle(cx - s * 0.072, ey, s * 0.025, 0x1F2937);
    list.circle(cx + s * 0.072, ey, s * 0.025, 0x1F2937);
    list.circle(cx - s * 0.078, ey - s * 0.007, s * 0.009, 0xFFFFFF);
    list.circle(cx + s * 0.066, ey - s * 0.007, s * 0.009, 0xFFFFFF);
    list.circle(cx - s * 0.11, ey + s * 0.048, s * 0.024, 0xF3B7B2);
    list.circle(cx + s * 0.11, ey + s * 0.048, s * 0.024, 0xF3B7B2);
    list.polyline(
        vec![
            (cx - s * 0.038, ey + s * 0.072),
            (cx, ey + s * 0.090),
            (cx + s * 0.038, ey + s * 0.072),
        ],
        0x9A4E32,
        (s * 0.022).max(1.1),
    );
}
