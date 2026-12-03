//! 设计令牌嵌入自 assets/design-tokens.json，字段对应原版 CSS 变量。

use std::collections::HashMap;
use std::sync::OnceLock;

const RAW: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/design-tokens.json"
));

/// 明暗两套。字段名与 index.css 的 CSS 变量一一对应（连字符换成下划线）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    dark: bool,
    pub background: u32,
    pub foreground: u32,
    pub muted: u32,
    pub surface: u32,
    pub surface_elevated: u32,
    pub surface_muted: u32,
    pub border: u32,
    pub area_navigation_default: u32,
    pub area_sidebar_default: u32,
    pub area_main_default: u32,
    pub area_assistant_default: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_foreground: u32,
    pub danger: u32,
    pub warning: u32,
    overlay_color: u32,
    overlay_opacity: u8,
}

impl Palette {
    /// Selected controls use a neutral surface; color is reserved for small cues.
    pub fn selection_background(&self) -> u32 {
        self.selection_background_on(self.surface)
    }

    pub fn selection_background_on(&self, surface: u32) -> u32 {
        mix(
            self.foreground,
            surface,
            if self.dark { 0.10 } else { 0.06 },
        )
    }

    pub fn selection_border(&self) -> u32 {
        mix(self.foreground, self.border, 0.24)
    }

    pub fn button_background(&self, hovered: bool) -> u32 {
        mix(
            self.foreground,
            self.surface,
            if self.dark {
                if hovered {
                    0.86
                } else {
                    0.94
                }
            } else if hovered {
                0.12
            } else {
                0.06
            },
        )
    }

    pub fn button_foreground(&self) -> u32 {
        if self.dark {
            self.surface
        } else {
            self.foreground
        }
    }

    /// Small semantic indicators may retain a tint; selected rows use neutral surfaces.
    pub fn accent_subtle(&self) -> u32 {
        mix(self.accent, self.surface, 0.10)
    }

    pub fn accent_text(&self) -> u32 {
        self.readable_color(self.accent, 4.5)
    }

    pub fn border_strong(&self) -> u32 {
        self.readable_color(self.border, 3.0)
    }

    pub fn focus_ring(&self) -> u32 {
        self.accent_text()
    }

    /// 收藏标记的黄色：浅色主题用较深的金色，深色主题用浅金色，保证可辨识。
    pub fn favorite_star(&self) -> u32 {
        if contrast(0xFFFFFF, self.background) > contrast(0x000000, self.background) {
            0xF6C56F
        } else {
            0xE3A008
        }
    }

    /// 幽灵控件悬停时的底色：比 surface_muted 更克制，在任意面板上都可见。
    pub fn hover_background(&self) -> u32 {
        mix(
            self.foreground,
            self.surface,
            if self.dark { 0.08 } else { 0.05 },
        )
    }

    /// 启用态开关使用强调色语义轨道；关闭态使用中性轨道。
    pub fn switch_track(&self, on: bool) -> u32 {
        if on {
            self.accent
        } else {
            mix(
                self.foreground,
                self.surface,
                if self.dark { 0.24 } else { 0.14 },
            )
        }
    }

    pub fn switch_thumb(&self) -> u32 {
        0xF5F6F7
    }

    fn readable_color(&self, color: u32, minimum: f32) -> u32 {
        let surfaces = [
            self.background,
            self.surface,
            self.surface_elevated,
            self.surface_muted,
            self.accent_subtle(),
            self.selection_background(),
            self.selection_background_on(self.background),
            self.selection_background_on(self.surface_elevated),
            self.selection_background_on(self.surface_muted),
        ]
        .map(|surface| luminance(surface) + 0.05);
        for step in 0..=32 {
            let candidate = mix(self.foreground, color, step as f32 / 32.0);
            let light = luminance(candidate) + 0.05;
            if surfaces
                .iter()
                .all(|surface| light.max(*surface) / light.min(*surface) >= minimum)
            {
                return candidate;
            }
        }
        self.foreground
    }

    pub fn overlay(&self) -> (u32, f32) {
        let base = tokens().palette(self.dark);
        (base.overlay_color, f32::from(base.overlay_opacity) / 100.0)
    }
}
/// 插件主题（`contributes.themes`）：只在与主题明暗一致的模式下生效；
/// 用户在外观设置里单独改过的颜色仍然优先。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginTheme {
    pub dark: bool,
    /// 主题令牌（见 `mochi_core::plugins::THEME_TOKENS`）→ 颜色。
    pub colors: Vec<(String, u32)>,
}

static PLUGIN_THEME: std::sync::RwLock<Option<PluginTheme>> = std::sync::RwLock::new(None);

/// 设置当前插件主题；返回是否有变化（调用方据此重绘）。
pub fn set_plugin_theme(theme: Option<PluginTheme>) -> bool {
    let mut current = PLUGIN_THEME.write().unwrap_or_else(|e| e.into_inner());
    if *current == theme {
        return false;
    }
    *current = theme;
    true
}

fn apply_plugin_theme(p: &mut Palette) {
    let guard = PLUGIN_THEME.read().unwrap_or_else(|e| e.into_inner());
    if let Some(theme) = guard.as_ref() {
        apply_theme(p, theme);
    }
}

fn apply_theme(p: &mut Palette, theme: &PluginTheme) {
    if theme.dark != p.dark {
        return;
    }
    for (token, color) in &theme.colors {
        let color = *color;
        match token.as_str() {
            "background" => p.background = color,
            "foreground" => p.foreground = color,
            "muted" => p.muted = color,
            "surface" => p.surface = color,
            "surfaceMuted" => p.surface_muted = color,
            "surfaceElevated" => p.surface_elevated = color,
            "border" => p.border = color,
            "accent" => *p = with_accent(*p, color, p.dark),
            "accentForeground" => p.accent_foreground = color,
            "danger" => p.danger = color,
            "warning" => p.warning = color,
            "navigationBackground" => p.area_navigation_default = color,
            "sidebarBackground" => p.area_sidebar_default = color,
            "mainBackground" => p.area_main_default = color,
            "aiPanelBackground" => p.area_assistant_default = color,
            _ => {}
        }
    }
}

pub fn configured_palette(dark: bool) -> Palette {
    let mut p = with_accent(
        *tokens().palette(dark),
        super::settings_values::color("appearance.accentColor", 0x3b82f6),
        dark,
    );
    apply_plugin_theme(&mut p);
    apply_custom_colors(&mut p);
    let opacity = super::settings_values::number("appearance.areaBackgroundOpacity", 100.0) / 100.0;
    let area = |key: &str, fallback: u32| {
        mix(
            resolve_area_color(super::settings_values::color(key, fallback), dark, fallback),
            p.background,
            opacity,
        )
    };
    p.area_navigation_default = area("appearance.navigationBackground", p.area_navigation_default);
    p.area_sidebar_default = area("appearance.sidebarBackground", p.area_sidebar_default);
    p.area_main_default = area("appearance.mainBackground", p.area_main_default);
    p.area_assistant_default = area("appearance.aiPanelBackground", p.area_assistant_default);
    p
}

fn apply_custom_colors(p: &mut Palette) {
    let mode = if p.dark { "dark" } else { "light" };
    let custom = |name: &str, fallback: u32| {
        super::settings_values::color(&format!("appearance.{mode}.{name}"), fallback)
    };
    p.background = custom("background", p.background);
    p.foreground = custom("foreground", p.foreground);
    p.muted = custom("muted", p.muted);
    p.surface = custom("surface", p.surface);
    p.surface_elevated = custom("surfaceElevated", p.surface_elevated);
    p.surface_muted = custom("surfaceMuted", p.surface_muted);
    p.border = custom("border", p.border);
    p.danger = custom("danger", p.danger);
}

/// 工作流继承工作区配色，避免独立底色遮住全局壁纸。
pub fn workflow_palette(base: &Palette) -> Palette {
    *base
}

/// 悬停时，按钮会避开文字
/// 颜色，因此自定义的白色或黑色强调色仍能保证按钮文字清晰可读。
pub fn with_accent(mut p: Palette, color: u32, dark: bool) -> Palette {
    p.dark = dark;
    if color == 0x22c55e {
        p.accent = if dark { 0x34d36b } else { 0x22c55e };
        p.accent_hover = if dark { 0x4ade80 } else { 0x16a34a };
        p.accent_foreground = 0x06150b;
        return p;
    }
    p.accent = if dark && luminance(color) < 0.15 {
        mix(color, 0xffffff, 0.75)
    } else {
        color
    };
    let light_text = luminance(p.accent) < 0.179;
    p.accent_foreground = if light_text { 0xffffff } else { 0x000000 };
    p.accent_hover = mix(p.accent, if light_text { 0x000000 } else { 0xffffff }, 0.88);
    p
}

/// 布局尺寸。宽度是可拖动面板的默认值，高度固定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub navigation_width: f32,
    pub navigation_collapsed_width: f32,
    pub sidebar_width: f32,
    pub ai_panel_width: f32,
    pub split_editor_ratio: f32,
    pub title_bar_height: f32,
    pub status_bar_height: f32,
    /// 标签栏默认高度，单位为 DIP，取自设计令牌 `layout.tabBarHeight`。
    pub tab_bar_height: f32,
    pub tab_bar_compact_height: f32,
    pub right_sidebar_toolbar_height: f32,
    pub split_pane_header_height: f32,
    pub resize_handle_width: f32,
    /// 正文最大行宽。0 表示不限宽（上游默认），不是"没设置"。
    pub editor_max_width: f32,
    pub editor_padding_left: f32,
    pub editor_padding_right: f32,
    pub editor_padding_top: f32,
    /// 无边框窗口右侧让给系统窗口控件（最小化/最大化/关闭）的宽度。
    pub title_bar_controls_width: f32,
}

/// 面板宽度和分栏比例的拖动范围。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clamps {
    pub navigation_min: f32,
    pub navigation_max: f32,
    pub ai_panel_min: f32,
    pub ai_panel_max_fraction: f32,
    pub split_ratio_min: f32,
    pub split_ratio_max: f32,
}

impl Clamps {
    pub fn navigation(&self, width: f32) -> f32 {
        width.clamp(self.navigation_min, self.navigation_max)
    }

    /// AI 面板上界是窗口宽度的一个比例，所以要带着窗口宽度算。
    pub fn ai_panel(&self, width: f32, window_width: f32) -> f32 {
        let max = (window_width * self.ai_panel_max_fraction).max(self.ai_panel_min);
        width.clamp(self.ai_panel_min, max)
    }

    /// 将编辑器分栏比例限制在布局令牌定义的范围内。
    #[allow(dead_code)]
    pub fn split_ratio(&self, ratio: f32) -> f32 {
        ratio.clamp(self.split_ratio_min, self.split_ratio_max)
    }
}

pub struct Tokens {
    pub light: Palette,
    pub dark: Palette,
    pub layout: Layout,
    pub clamps: Clamps,
}

impl Tokens {
    pub fn palette(&self, dark: bool) -> &Palette {
        if dark {
            &self.dark
        } else {
            &self.light
        }
    }
}

/// 通用列表行高（大纲面板、滚轮步长）。文件树有自己的 34px（见 `ui::sidebar`）。
pub const ROW_HEIGHT: f32 = 26.0;
pub const BODY_FONT_SIZE: f32 = 13.0;
pub const TITLE_FONT_SIZE: f32 = 13.0;
pub const CAPTION_FONT_SIZE: f32 = 12.0;

pub const CORNER_RADIUS_SETTING_KEY: &str = "appearance.cornerRadius";
pub const DEFAULT_CORNER_RADIUS: f32 = 6.0;
const CORNER_RADIUS_SCALE_REF: f32 = 6.0;
pub const MAX_CORNER_RADIUS: f32 = 16.0;

pub const RADIUS_SMALL: f32 = 4.0;
pub const RADIUS_CONTROL: f32 = 6.0;
pub const RADIUS_DIALOG: f32 = 10.0;

/// 当前生效的全局圆角基准值（px，`0` 为完全直角，默认 `6`）。
pub fn corner_radius_base() -> f32 {
    super::settings_values::number(CORNER_RADIUS_SETTING_KEY, DEFAULT_CORNER_RADIUS)
        .clamp(0.0, MAX_CORNER_RADIUS)
}

/// 相对于控件基准常量（`RADIUS_CONTROL = 6.0`）的全局圆角缩放倍率。
pub fn corner_radius_scale() -> f32 {
    (corner_radius_base() / CORNER_RADIUS_SCALE_REF).max(0.0)
}

/// 将控件逻辑圆角按全局圆角基准等比缩放，同时保留 `0.0` 显式直角与胶囊/圆点比例。
pub fn effective_radius_for(radius: f32, rect: super::layout::Rect, base: f32) -> f32 {
    if !radius.is_finite() || radius <= 0.0 {
        return 0.0;
    }
    let max_r = (rect.width().min(rect.height()) * 0.5).max(0.0);
    if max_r <= 0.0 {
        return 0.0;
    }
    let scale = (base.clamp(0.0, MAX_CORNER_RADIUS) / CORNER_RADIUS_SCALE_REF).max(0.0);
    if scale <= 0.0 {
        return 0.0;
    }
    if radius >= max_r - 0.5 {
        (max_r * scale.min(1.0)).min(max_r)
    } else {
        (radius * scale).clamp(0.0, max_r)
    }
}

/// 根据当前设置计算实际渲染圆角。
pub fn effective_radius(radius: f32, rect: super::layout::Rect) -> f32 {
    effective_radius_for(radius, rect, corner_radius_base())
}
pub const MIN_HIT_SIZE: f32 = 28.0;
pub const SCROLL_STEP: f32 = 72.0;
/// 源码编辑面的字号档。使用等宽字体，便于对齐 Markdown 缩进与代码围栏。
pub const EDIT_STYLE: crate::ui::draw::TextStyle = crate::ui::draw::TextStyle::Mono;
/// 配合 zh-CN 区域标签使用该字族，以引导 DirectWrite 选用中文字形。
pub const UI_FONT: &str = "Microsoft YaHei UI";

/// 解析后的令牌，进程内只解一次。
pub fn tokens() -> &'static Tokens {
    static CELL: OnceLock<Tokens> = OnceLock::new();
    CELL.get_or_init(|| {
        parse(RAW).expect(
            "design-tokens.json 解析失败（这是编译期嵌入的资源，解不开说明抽取脚本产出坏了）",
        )
    })
}

fn parse(raw: &str) -> Option<Tokens> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    Some(Tokens {
        light: palette(&v["colors"]["light"])?,
        dark: palette(&v["colors"]["dark"])?,
        layout: Layout {
            navigation_width: num(&v["layout"]["navigationWidth"])?,
            navigation_collapsed_width: num(&v["layout"]["navigationCollapsedWidth"])?,
            sidebar_width: num(&v["layout"]["sidebarWidth"])?,
            ai_panel_width: num(&v["layout"]["aiPanelWidth"])?,
            split_editor_ratio: num(&v["layout"]["splitEditorRatio"])?,
            title_bar_height: num(&v["layout"]["titleBarHeight"])?,
            status_bar_height: num(&v["layout"]["statusBarHeight"])?,
            tab_bar_height: num(&v["layout"]["tabBarHeight"])?,
            tab_bar_compact_height: num(&v["layout"]["tabBarCompactHeight"])?,
            right_sidebar_toolbar_height: num(&v["layout"]["rightSidebarToolbarHeight"])?,
            split_pane_header_height: num(&v["layout"]["splitPaneHeaderHeight"])?,
            resize_handle_width: num(&v["layout"]["resizeHandleWidth"])?,
            editor_max_width: num(&v["layout"]["editorMaxWidth"])?,
            editor_padding_left: num(&v["layout"]["editorPaddingLeft"])?,
            editor_padding_right: num(&v["layout"]["editorPaddingRight"])?,
            editor_padding_top: num(&v["layout"]["editorPaddingTop"])?,
            title_bar_controls_width: num(&v["layout"]["titleBarControlsWidth"])?,
        },
        clamps: Clamps {
            navigation_min: num(&v["clamps"]["navigationMin"])?,
            navigation_max: num(&v["clamps"]["navigationMax"])?,
            ai_panel_min: num(&v["clamps"]["aiPanelMin"])?,
            ai_panel_max_fraction: num(&v["clamps"]["aiPanelMaxFraction"])?,
            split_ratio_min: num(&v["clamps"]["splitRatioMin"])?,
            split_ratio_max: num(&v["clamps"]["splitRatioMax"])?,
        },
    })
}

fn num(v: &serde_json::Value) -> Option<f32> {
    v.as_f64().map(|n| n as f32)
}

fn palette(v: &serde_json::Value) -> Option<Palette> {
    let c = |key: &str| hex(v[key].as_str()?);
    Some(Palette {
        dark: luminance(c("background")?) < 0.5,
        background: c("background")?,
        foreground: c("foreground")?,
        muted: c("muted")?,
        surface: c("surface")?,
        surface_elevated: c("surface-elevated")?,
        surface_muted: c("surface-muted")?,
        border: c("border")?,
        area_navigation_default: c("area-navigation-default")?,
        area_sidebar_default: c("area-sidebar-default")?,
        area_main_default: c("area-main-default")?,
        area_assistant_default: c("area-assistant-default")?,
        accent: c("accent")?,
        accent_hover: c("accent-hover")?,
        accent_foreground: c("accent-foreground")?,
        danger: c("danger")?,
        warning: c("warning")?,
        overlay_color: c("overlay-color")?,
        overlay_opacity: v["overlay-opacity"].as_u64()?.min(100) as u8,
    })
}

/// `#rrggbb` / `#rgb` → `0xRRGGBB`。
fn hex(s: &str) -> Option<u32> {
    let trimmed = s.trim();
    if !trimmed.starts_with('#') || !matches!(trimmed.len(), 4 | 7) {
        return None;
    }
    mochi_core::color::parse_hex_rgb(trimmed)
}

#[allow(dead_code)]
/// 未走令牌的 CSS 暗色分支依赖此判断，例如代码块卡片。
pub fn is_dark(p: &Palette) -> bool {
    p.dark
}

pub fn luminance(color: u32) -> f32 {
    let channel = |shift: u32| {
        let c = ((color >> shift) & 0xFF) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    channel(16) * 0.2126 + channel(8) * 0.7152 + channel(0) * 0.0722
}

pub fn contrast(a: u32, b: u32) -> f32 {
    let a = luminance(a) + 0.05;
    let b = luminance(b) + 0.05;
    a.max(b) / a.min(b)
}

/// 线性插值混色。`t` 是 `color` 所占比例，对应 CSS 的
/// `color-mix(in srgb, color t%, fallback)`。
pub fn mix(color: u32, fallback: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |shift: u32| {
        let a = ((color >> shift) & 0xFF) as f32;
        let b = ((fallback >> shift) & 0xFF) as f32;
        (a * t + b * (1.0 - t)).round().clamp(0.0, 255.0) as u32
    };
    (lerp(16) << 16) | (lerp(8) << 8) | lerp(0)
}

/// 自定义底色与主题反差过大时，混入备用颜色；阈值与旧版一致。
#[allow(dead_code)]
pub fn resolve_area_color(color: u32, dark_theme: bool, fallback: u32) -> u32 {
    let l = luminance(color);
    if dark_theme && l > 0.42 {
        mix(color, fallback, 0.12)
    } else if !dark_theme && l < 0.14 {
        mix(color, fallback, 0.10)
    } else {
        color
    }
}

/// 供调试/校验用：把原始 JSON 里的颜色表整份取出来。
#[allow(dead_code)]
pub fn raw_colors(dark: bool) -> HashMap<String, String> {
    let v: serde_json::Value = serde_json::from_str(RAW).unwrap_or(serde_json::Value::Null);
    let key = if dark { "dark" } else { "light" };
    v["colors"][key]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_tokens_parse() {
        let t = tokens();
        assert_eq!(t.light.background, 0xF6F7F8);
        assert_eq!(t.dark.background, 0x121516);
    }

    #[test]
    fn semantic_foregrounds_remain_readable_on_both_themes_and_custom_accents() {
        for dark in [false, true] {
            for accent in [0x3b82f6, 0x22c55e, 0xa855f7, 0xffffff, 0x000000, 0xf97316] {
                let p = with_accent(*tokens().palette(dark), accent, dark);
                for surface in [
                    p.background,
                    p.surface,
                    p.surface_muted,
                    p.surface_elevated,
                    p.accent_subtle(),
                    p.selection_background(),
                ] {
                    assert!(contrast(p.foreground, surface) >= 4.5);
                    assert!(contrast(p.accent_text(), surface) >= 4.5);
                    assert!(contrast(p.focus_ring(), surface) >= 3.0);
                    assert!(contrast(p.border_strong(), surface) >= 3.0);
                }
                for surface in [p.background, p.surface, p.surface_muted, p.surface_elevated] {
                    assert!(contrast(p.muted, surface) >= 4.5);
                    assert!(contrast(p.warning, surface) >= 4.5);
                }
                for hovered in [false, true] {
                    assert!(contrast(p.button_foreground(), p.button_background(hovered)) >= 4.5);
                }
                assert!(contrast(p.foreground, p.selection_background()) >= 4.5);
            }
        }
    }

    #[test]
    fn neutral_actions_stay_light_and_readable_independently_of_the_accent() {
        for dark in [false, true] {
            for accent in [0x000000, 0xffffff, 0x3b82f6, 0x22c55e, 0xa855f7] {
                let p = with_accent(*tokens().palette(dark), accent, dark);
                for hovered in [false, true] {
                    let background = p.button_background(hovered);
                    assert!(luminance(background) >= 0.55);
                    assert!(contrast(p.button_foreground(), background) >= 4.5);
                }
                assert_ne!(p.button_background(false), p.button_background(true));
                assert_eq!(p.switch_track(true), p.accent);
                assert_ne!(p.switch_track(true), p.switch_track(false));
                if !dark {
                    assert!(luminance(p.switch_track(false)) >= 0.55);
                }
            }
        }
    }

    #[test]
    fn custom_accents_keep_button_labels_readable_in_both_modes() {
        assert_eq!(tokens().light.accent, 0x3b82f6);
        for dark in [false, true] {
            for color in [
                0x22c55e, 0x3b82f6, 0xa855f7, 0xffffff, 0x000000, 0xf97316, 0x64748b,
            ] {
                let p = with_accent(*tokens().palette(dark), color, dark);
                for background in [p.accent, p.accent_hover] {
                    let a = luminance(background) + 0.05;
                    let b = luminance(p.accent_foreground) + 0.05;
                    assert!(a.max(b) / a.min(b) >= 4.5);
                }
                let workflow = workflow_palette(&p);
                assert_eq!(workflow.accent, p.accent);
                assert_eq!(workflow.accent_foreground, p.accent_foreground);
            }
        }
    }

    #[test]
    fn default_blue_matches_tokens_and_preserves_saved_green() {
        super::super::settings_values::reset();
        for dark in [false, true] {
            let p = configured_palette(dark);
            let base = tokens().palette(dark);
            assert_eq!(p.accent, 0x3b82f6);
            assert_eq!(p.accent, base.accent);
            assert_eq!(p.accent_hover, base.accent_hover);
            assert_eq!(p.accent_foreground, base.accent_foreground);
            assert!(contrast(p.accent, p.accent_foreground) >= 4.5);
            assert!(contrast(p.accent_hover, p.accent_foreground) >= 4.5);
        }
        super::super::settings_values::override_for_preview(&[(
            "appearance.accentColor",
            mochi_core::app_settings::SettingValue::Text("#22c55e".into()),
        )]);
        assert_eq!(configured_palette(false).accent, 0x22c55e);
        assert_eq!(configured_palette(true).accent, 0x34d36b);
        super::super::settings_values::reset();
    }

    #[test]
    fn the_layout_defaults_match_the_workspace_store() {
        let l = tokens().layout;
        assert_eq!(l.navigation_width, 220.0);
        assert_eq!(l.sidebar_width, 260.0);
        assert_eq!(l.ai_panel_width, 420.0);
        assert_eq!(l.navigation_collapsed_width, 60.0);
        assert_eq!(l.title_bar_height, 32.0);
        assert_eq!(l.right_sidebar_toolbar_height, 40.0);
        assert_eq!(l.status_bar_height, 24.0);
    }

    #[test]
    fn the_editor_is_unbounded_and_left_aligned_by_default() {
        // editorMaxWidth = 0 表示不限宽，不是未设置。
        let l = tokens().layout;
        assert_eq!(l.editor_max_width, 0.0);
        assert_eq!(l.editor_padding_left, 24.0);
        assert_eq!(l.editor_padding_right, 24.0);
        assert_eq!(l.editor_padding_top, 32.0);
    }

    #[test]
    fn the_title_bar_leaves_room_for_the_system_window_buttons() {
        // 三个 46px 的窗口按钮
        assert_eq!(tokens().layout.title_bar_controls_width, 138.0);
    }

    #[test]
    fn the_compact_tab_bar_is_shorter_than_the_normal_one() {
        // py-1.5 比 py-2 每边少 2px，共 4px
        let l = tokens().layout;
        assert_eq!(l.tab_bar_height - l.tab_bar_compact_height, 4.0);
        assert_eq!(l.tab_bar_height, 37.0);
    }

    #[test]
    fn every_light_color_has_a_dark_counterpart() {
        // 少一个就意味着某个面板在暗色下会回落到亮色值。
        // 除抽取脚本外，在 Rust 测试侧再次校验，防止手动修改 JSON 时遗漏配对键。
        let light = raw_colors(false);
        let dark = raw_colors(true);
        assert!(!light.is_empty());
        assert_eq!(light.len(), dark.len());
        for key in light.keys() {
            assert!(dark.contains_key(key), "暗色主题缺 {key}");
        }
    }

    #[test]
    fn short_hex_expands_the_way_css_does() {
        assert_eq!(hex("#abc"), Some(0xAABBCC));
        assert_eq!(hex("#AABBCC"), Some(0xAABBCC));
        assert_eq!(hex("abc"), None);
        assert_eq!(hex("#12345"), None);
    }

    #[test]
    fn luminance_matches_reference_values() {
        // 相对亮度：纯白为 1、纯黑为 0
        assert!((luminance(0xFFFFFF) - 1.0).abs() < 1e-4);
        assert!(luminance(0x000000).abs() < 1e-6);
        // 绿色通道权重最高，纯绿应当明显亮于纯蓝
        assert!(luminance(0x00FF00) > luminance(0x0000FF));
    }

    #[test]
    fn a_light_custom_color_is_toned_down_under_the_dark_theme() {
        // 暗色主题下用户选了近白色：直接用会把面板刷成白的
        let toned = resolve_area_color(0xFFFFFF, true, 0x121516);
        assert_ne!(toned, 0xFFFFFF);
        assert!(luminance(toned) < 0.25);
    }

    #[test]
    fn a_mid_tone_color_passes_through_untouched() {
        // 亮度落在 0.14~0.42 之间的颜色两边都不动它
        let mid = 0x808080;
        assert!(luminance(mid) > 0.14 && luminance(mid) < 0.42);
        assert_eq!(resolve_area_color(mid, true, 0x121516), mid);
        assert_eq!(resolve_area_color(mid, false, 0xF6F7F8), mid);
    }

    #[test]
    fn mix_at_the_extremes_returns_the_endpoints() {
        assert_eq!(mix(0xFF0000, 0x0000FF, 1.0), 0xFF0000);
        assert_eq!(mix(0xFF0000, 0x0000FF, 0.0), 0x0000FF);
        assert_eq!(mix(0x000000, 0xFFFFFF, 0.5), 0x808080);
    }

    #[test]
    fn the_ai_panel_clamp_follows_the_window_width() {
        let c = tokens().clamps;
        // 宽窗口：上界是 45% 窗宽
        assert_eq!(c.ai_panel(2000.0, 2000.0), 900.0);
        // 窄窗口：45% 低于下界 340 时取下界值，防止面板过窄不可见
        assert_eq!(c.ai_panel(100.0, 600.0), 340.0);
    }

    #[test]
    fn the_navigation_clamp_matches_the_electron_range() {
        let c = tokens().clamps;
        assert_eq!(c.navigation(10.0), 48.0);
        assert_eq!(c.navigation(9999.0), 300.0);
        assert_eq!(c.navigation(220.0), 220.0);
    }

    #[test]
    fn the_split_ratio_never_collapses_a_pane_entirely() {
        let c = tokens().clamps;
        assert_eq!(c.split_ratio(0.0), 0.2);
        assert_eq!(c.split_ratio(1.0), 0.8);
    }

    #[test]
    fn effective_radius_scales_proportionally_and_preserves_square_and_caps() {
        let card = super::super::layout::Rect::from_size(0.0, 0.0, 240.0, 120.0);
        let btn = super::super::layout::Rect::from_size(0.0, 0.0, 100.0, 32.0);
        let toggle = super::super::layout::Rect::from_size(0.0, 0.0, 44.0, 24.0);

        // 显式 0.0 始终保持直角
        assert_eq!(effective_radius_for(0.0, card, DEFAULT_CORNER_RADIUS), 0.0);
        assert_eq!(effective_radius_for(0.0, card, 12.0), 0.0);

        // 默认 6px：1:1 基准标尺
        assert_eq!(
            effective_radius_for(RADIUS_CONTROL, btn, DEFAULT_CORNER_RADIUS),
            6.0
        );
        assert_eq!(effective_radius_for(9.0, card, DEFAULT_CORNER_RADIUS), 9.0);
        assert_eq!(
            effective_radius_for(RADIUS_DIALOG, card, DEFAULT_CORNER_RADIUS),
            10.0
        );
        assert_eq!(
            effective_radius_for(12.0, toggle, DEFAULT_CORNER_RADIUS),
            12.0
        );

        // 3px 档（0.5x）：微圆角缩放
        assert_eq!(effective_radius_for(RADIUS_CONTROL, btn, 3.0), 3.0);
        assert_eq!(effective_radius_for(9.0, card, 3.0), 4.5);
        assert_eq!(effective_radius_for(RADIUS_DIALOG, card, 3.0), 5.0);

        // 设为 0px：所有控件平滑回退至完全直角
        assert_eq!(effective_radius_for(RADIUS_CONTROL, btn, 0.0), 0.0);
        assert_eq!(effective_radius_for(9.0, card, 0.0), 0.0);
        assert_eq!(effective_radius_for(12.0, toggle, 0.0), 0.0);

        // 设为 12px（2x）：控件与卡片放大且不超过高度一半
        assert_eq!(effective_radius_for(RADIUS_CONTROL, btn, 12.0), 12.0);
        assert_eq!(effective_radius_for(9.0, card, 12.0), 18.0);
        assert_eq!(effective_radius_for(12.0, toggle, 12.0), 12.0);

        // 设为 16px：小按钮自动钳制到短边一半（16px）
        assert_eq!(effective_radius_for(RADIUS_DIALOG, btn, 16.0), 16.0);
    }
}

#[cfg(test)]
mod plugin_theme_tests {
    use super::*;

    #[test]
    fn plugin_themes_apply_only_in_their_mode() {
        let theme = PluginTheme {
            dark: true,
            colors: vec![("background".into(), 0x232136), ("accent".into(), 0xc4a7e7)],
        };
        let mut dark = *tokens().palette(true);
        dark.dark = true;
        apply_theme(&mut dark, &theme);
        assert_eq!(dark.background, 0x232136);
        assert_eq!(dark.accent, 0xc4a7e7);
        let mut light = *tokens().palette(false);
        let before = light.background;
        apply_theme(&mut light, &theme);
        assert_eq!(light.background, before);
        assert!(!set_plugin_theme(None));
    }
}
