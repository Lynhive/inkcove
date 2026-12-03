//! 原生调色板的预设色值与菜单动作映射。
use super::*;
use crate::ui::popup_menu::{ColorPaletteConfig, DefaultSwatch};

#[derive(Clone, Copy)]
pub(super) enum ColorChoices {
    Text,
    Highlight,
    Accent,
    Background,
}

pub(super) const DEFAULT_TEXT_COLOR: u32 = 0xDF2A3F;
pub(super) const DEFAULT_HIGHLIGHT_COLOR: u32 = 0xFBDE28;
const RECENT_CUSTOM_COLORS_KEY: &str = "mochi:recent-custom-colors";
const MAX_RECENT_CUSTOM_COLORS: usize = 10;

// 10×7 颜色矩阵：
// 第 0 行为独立分隔的 10 阶中性灰度，第 1 行为 10 组主色相，第 2..=6 行为由浅入深的明度梯度。
const TEN_COLUMN_MATRIX: &[u32] = &[
    // Row 0: Grayscale
    0x000000, 0x262626, 0x595959, 0x8C8C8C, 0xBFBFBF, 0xD9D9D9, 0xE8E8E8, 0xF0F0F0, 0xF5F5F5,
    0xFFFFFF, // Row 1: Vivid hues
    0xDF2A3F, 0xED740C, 0xECAA04, 0xFBDE28, 0x74B602, 0x1DC0C9, 0x117CEE, 0x2F4BDA, 0x601BDE,
    0xD22D8D, // Row 2: Softest pastels (includes #FFF2CC)
    0xFBE4E7, 0xFDEBD9, 0xFFF2CC, 0xFEF9D9, 0xEEF8D9, 0xDCF6F7, 0xDCEBFC, 0xE0E5FA, 0xE8DDFB,
    0xF8E0EF, // Row 3: Light marker tints (includes #FFE599)
    0xF7B2BA, 0xF9CA9E, 0xFFE599, 0xFDF09E, 0xCBE79A, 0x9BE7EB, 0x9EC9F8, 0xACB8F0, 0xC2A6F3,
    0xEDAAD3, // Row 4: Medium-vivid tones
    0xEB6F7D, 0xF29B4B, 0xF3C346, 0xFCE65B, 0x97CB3B, 0x4CD2D9, 0x4D9DF3, 0x647AE4, 0x8B56E8,
    0xE063AC, // Row 5: Rich dark tones
    0xA81D2D, 0xB35606, 0xB38002, 0xC4AB14, 0x558701, 0x138E95, 0x0B5BB0, 0x2035A3, 0x4512A3,
    0x9C1E67, // Row 6: Deepest shades
    0x6E101B, 0x753702, 0x755300, 0x806F08, 0x375700, 0x0A5B60, 0x063B73, 0x132069, 0x2B0969,
    0x631141,
];

const ACCENT: &[u32] = &[
    0xD64545, 0xD97706, 0xB58900, 0x25804C, 0x2878C7, 0x8056B3, 0x64748B, 0x111827, 0xEF4444,
    0xF97316, 0xEAB308, 0x22C55E, 0x14B8A6, 0x3B82F6, 0xA855F7, 0xEC4899,
];
const BACKGROUND: &[u32] = &[
    0xF6DADA, 0xF8E3CB, 0xF3EDC3, 0xD5EBDC, 0xD5E6F6, 0xE5DCF2, 0xE5E7EB, 0xFFFFFF, 0xFFF2CC,
    0xFFE599, 0xFCE4D6, 0xF4CCCC, 0xD9EAD3, 0xD0E0E3, 0xCFE2F3, 0xD9D2E9,
];

impl App {
    pub(super) fn is_preset_matrix_color(color: u32) -> bool {
        TEN_COLUMN_MATRIX.contains(&color)
    }

    pub(super) fn recent_custom_colors(&self) -> Vec<u32> {
        self.settings
            .get(RECENT_CUSTOM_COLORS_KEY)
            .map(|raw| {
                let mut out = Vec::new();
                for token in raw.split(',') {
                    if let Some(color) = crate::ui::styles::color(token.trim()) {
                        if !out.contains(&color) {
                            out.push(color);
                        }
                    }
                }
                out.truncate(MAX_RECENT_CUSTOM_COLORS);
                out
            })
            .unwrap_or_default()
    }

    pub(super) fn record_custom_color(&mut self, color: u32) {
        if Self::is_preset_matrix_color(color) {
            return;
        }
        let mut recent = self.recent_custom_colors();
        recent.retain(|&existing| existing != color);
        recent.insert(0, color);
        recent.truncate(MAX_RECENT_CUSTOM_COLORS);
        let serialized = recent
            .iter()
            .map(|c| format!("#{c:06X}"))
            .collect::<Vec<_>>()
            .join(",");
        self.settings.set(RECENT_CUSTOM_COLORS_KEY, &serialized);
        let _ = self.settings.flush();
    }

    pub(super) fn last_editor_color(&self, highlight: bool) -> u32 {
        self.settings
            .get(if highlight {
                "mochi:last-highlight-color"
            } else {
                "mochi:last-text-color"
            })
            .and_then(|s| crate::ui::styles::color(&s))
            .unwrap_or(if highlight {
                DEFAULT_HIGHLIGHT_COLOR
            } else {
                DEFAULT_TEXT_COLOR
            })
    }

    pub(super) fn editor_active_color(&self, highlight: bool) -> Option<u32> {
        self.shell
            .active()
            .and_then(|tab| tab.buffer())
            .and_then(|buffer| {
                let (start, end) = buffer.selection();
                let source = buffer.text();
                source[..start]
                    .match_indices('<')
                    .rev()
                    .find_map(|(at, _)| {
                        let span = crate::ui::styles::html_span(&source[at..])?;
                        (at + span.body_start <= start && at + span.body_end >= end)
                            .then_some(if highlight { span.bg } else { span.fg })
                            .flatten()
                    })
            })
    }

    pub(super) fn color_palette_config_for(
        &self,
        items: &[MenuItem<MenuAction>],
        current: Option<u32>,
    ) -> ColorPaletteConfig<MenuAction> {
        let template = items
            .iter()
            .find(|item| item.color.is_some())
            .map(|item| item.action.clone());
        let clear_fill = matches!(
            &template,
            Some(MenuAction::TextColor(true, _))
                | Some(MenuAction::SetTreeColor(
                    _,
                    crate::ui::tree_preferences::ColorTarget::Background,
                    _
                ))
        );
        ColorPaletteConfig {
            default_swatch: if clear_fill {
                DefaultSwatch::ClearFill
            } else {
                DefaultSwatch::Solid
            },
            recent_colors: self.recent_custom_colors(),
            show_recent_section: true,
            system_picker: template.map(|tpl| MenuAction::PickSystemColor(Box::new(tpl), current)),
        }
    }

    pub(super) fn color_picker_action(template: &MenuAction, color: u32) -> MenuAction {
        match template {
            MenuAction::TextColor(highlight, _) => MenuAction::TextColor(*highlight, color),
            MenuAction::SetTreeColor(path, target, _) => {
                MenuAction::SetTreeColor(path.clone(), *target, Some(color))
            }
            MenuAction::SetColorSetting(index, _) => {
                MenuAction::SetColorSetting(*index, format!("#{color:06X}"))
            }
            MenuAction::OutlineColor { heading, .. } => MenuAction::OutlineColor {
                heading: *heading,
                color: Some(color),
            },
            MenuAction::AiSession(id, _) => MenuAction::AiSession(
                id.clone(),
                ai_sessions::SessionAction::Color(Some(format!("#{color:06X}"))),
            ),
            MenuAction::AgendaColor(_) => MenuAction::AgendaColor(Some(format!("#{color:06X}"))),
            _ => template.clone(),
        }
    }

    pub(super) fn color_picker_items(
        choices: ColorChoices,
        current: Option<u32>,
        default: MenuItem<MenuAction>,
        template: MenuAction,
    ) -> Vec<MenuItem<MenuAction>> {
        let colors = match choices {
            ColorChoices::Text | ColorChoices::Highlight => TEN_COLUMN_MATRIX,
            ColorChoices::Accent => ACCENT,
            ColorChoices::Background => BACKGROUND,
        };
        let mut items = vec![default.checked(current.is_none())];
        items.extend(colors.iter().map(|color| {
            MenuItem::new(
                format!("#{color:06X}"),
                Self::color_picker_action(&template, *color),
            )
            .color(*color)
            .checked(current == Some(*color))
        }));
        items
    }

    pub(super) fn open_color_menu_submenu(
        &mut self,
        items: Vec<MenuItem<MenuAction>>,
        current: Option<u32>,
    ) {
        let Some((depth, index)) = self.overlays.menu_submenu_target else {
            return;
        };
        let config = self.color_palette_config_for(&items, current);
        let viewport = self.renderer.viewport();
        if let Some(menu) = self.overlays.menu.as_mut() {
            if menu.open_submenu_at(depth, index, items, viewport) {
                menu.enable_color_palette_with_config_at(
                    depth + 1,
                    current,
                    Self::color_picker_action,
                    config,
                    viewport,
                );
            }
        }
    }

    pub(super) fn editor_color_items(
        &self,
        highlight: bool,
    ) -> (Vec<MenuItem<MenuAction>>, Option<u32>) {
        // Inspect the innermost style surrounding the selection; opening a palette never moves it.
        let current = self.editor_active_color(highlight);
        let fallback = if highlight {
            DEFAULT_HIGHLIGHT_COLOR
        } else {
            DEFAULT_TEXT_COLOR
        };
        let items = Self::color_picker_items(
            if highlight {
                ColorChoices::Highlight
            } else {
                ColorChoices::Text
            },
            current,
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.color.default"),
                MenuAction::ClearTextColor(highlight),
            ),
            MenuAction::TextColor(highlight, fallback),
        );
        (items, current)
    }
}
