//! 颜色菜单复用 `Menu` 的定位、命中检测与动作分派。
//! 支持 10 列色板矩阵、独立单色顶行、最近使用自定义色，以及带 HEX 输入与系统取色器的可展开页脚。
use super::*;
use crate::ui::interaction::ScrollState;

const PAD_X: f32 = 12.0;
const GAP: f32 = 4.0;
const MONO_ROW_GAP: f32 = 8.0;
const ROW: f32 = 32.0;
const INPUT: f32 = 32.0;
const SECTION_LABEL_H: f32 = 18.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DefaultSwatch {
    /// 实心前景色块（用于文字颜色“默认”重置行左侧示意）。
    #[default]
    Solid,
    /// 带斜线的空心清除色块（用于背景/高亮颜色重置）。
    ClearFill,
}

#[derive(Debug, Clone)]
pub struct ColorPaletteConfig<A: Clone> {
    pub default_swatch: DefaultSwatch,
    pub recent_colors: Vec<u32>,
    pub show_recent_section: bool,
    pub system_picker: Option<A>,
}

impl<A: Clone> Default for ColorPaletteConfig<A> {
    fn default() -> Self {
        Self {
            default_swatch: DefaultSwatch::Solid,
            recent_colors: Vec::new(),
            show_recent_section: false,
            system_picker: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ColorPalette<A: Clone> {
    current: Option<u32>,
    default_swatch: DefaultSwatch,
    preset_indices: Vec<usize>,
    recent_indices: Vec<usize>,
    show_recent_section: bool,
    custom_index: usize,
    system_picker_index: Option<usize>,
    template: A,
    action: fn(&A, u32) -> A,
    pub(super) custom_open: bool,
    pub(super) more_hovered: bool,
    pub(super) more_focused: bool,
    pub(super) input_focused: bool,
}

/// RGB hex accepts the short and full forms used by the other native color fields.
pub fn parse_hex(value: &str) -> Option<u32> {
    let value = value.trim();
    let hex = value.strip_prefix('#').unwrap_or(value);
    if !matches!(hex.len(), 3 | 6) || !hex.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    mochi_core::color::parse_hex_rgb(hex)
}

fn paint_rainbow_wheel(list: &mut DrawList, rect: Rect, p: &Palette) {
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let ring = 4.6_f32;
    let dot = 5.6_f32;
    const STOPS: [u32; 6] = [
        0xDF2A3F, // Red
        0xFBDE28, // Yellow
        0x74B602, // Green
        0x1DC0C9, // Cyan
        0x117CEE, // Blue
        0xD22D8D, // Magenta
    ];
    for (i, &color) in STOPS.iter().enumerate() {
        let angle = (i as f32) * std::f32::consts::TAU / 6.0 - std::f32::consts::FRAC_PI_2;
        let x = cx + ring * angle.cos() - dot * 0.5;
        let y = cy + ring * angle.sin() - dot * 0.5;
        list.rounded_rect(Rect::from_size(x, y, dot, dot), dot * 0.5, color);
    }
    let hole = 4.6_f32;
    list.rounded_rect(
        Rect::from_size(cx - hole * 0.5, cy - hole * 0.5, hole, hole),
        hole * 0.5,
        p.surface,
    );
}

impl<A: Clone> Menu<A> {
    /// Items with swatches form the grid; plain items remain full-width default actions.
    pub fn with_color_palette(
        mut self,
        current: Option<u32>,
        action: fn(&A, u32) -> A,
        viewport: Rect,
    ) -> Self {
        self.enable_color_palette_with_config(
            current,
            action,
            ColorPaletteConfig::default(),
            viewport,
        );
        self
    }

    pub fn with_color_palette_config(
        mut self,
        current: Option<u32>,
        action: fn(&A, u32) -> A,
        config: ColorPaletteConfig<A>,
        viewport: Rect,
    ) -> Self {
        self.enable_color_palette_with_config(current, action, config, viewport);
        self
    }

    pub fn enable_color_palette_at(
        &mut self,
        depth: usize,
        current: Option<u32>,
        action: fn(&A, u32) -> A,
        viewport: Rect,
    ) {
        self.enable_color_palette_with_config_at(
            depth,
            current,
            action,
            ColorPaletteConfig::default(),
            viewport,
        );
    }

    pub fn enable_color_palette_with_config_at(
        &mut self,
        depth: usize,
        current: Option<u32>,
        action: fn(&A, u32) -> A,
        config: ColorPaletteConfig<A>,
        viewport: Rect,
    ) {
        if depth == 0 {
            self.enable_color_palette_with_config(current, action, config, viewport);
        } else if let Some(child) = self.submenu.as_deref_mut() {
            child.enable_color_palette_with_config_at(depth - 1, current, action, config, viewport);
        }
    }

    fn enable_color_palette_with_config(
        &mut self,
        current: Option<u32>,
        action: fn(&A, u32) -> A,
        config: ColorPaletteConfig<A>,
        viewport: Rect,
    ) {
        if let Some(old) = self.color_palette.take() {
            let mut remove = vec![old.custom_index];
            remove.extend(old.recent_indices);
            if let Some(sys) = old.system_picker_index {
                remove.push(sys);
            }
            remove.sort_unstable();
            remove.dedup();
            for index in remove.into_iter().rev() {
                if index < self.items.len() {
                    self.items.remove(index);
                }
            }
        }
        let Some(template) = self
            .items
            .iter()
            .find(|item| item.color.is_some())
            .map(|item| item.action.clone())
        else {
            return;
        };
        let preset_indices: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| item.color.map(|_| i))
            .collect();
        let preset_colors: Vec<u32> = preset_indices
            .iter()
            .filter_map(|&i| self.items[i].color)
            .collect();
        let max_cols = if preset_indices.len() >= 50 && preset_indices.len().is_multiple_of(10) {
            10
        } else {
            8
        };

        // Build recent custom swatches (excluding built-in presets, keeping active custom color visible).
        let mut recent: Vec<u32> = Vec::new();
        if let Some(active) = current.filter(|c| !preset_colors.contains(c)) {
            recent.push(active);
        }
        for color in config.recent_colors {
            if !preset_colors.contains(&color) && !recent.contains(&color) {
                recent.push(color);
            }
        }
        recent.truncate(max_cols);

        let mut recent_indices = Vec::with_capacity(recent.len());
        for color in recent {
            let idx = self.items.len();
            self.items.push(
                MenuItem::new(format!("#{color:06X}"), action(&template, color))
                    .color(color)
                    .checked(current == Some(color)),
            );
            recent_indices.push(idx);
        }

        let custom_index = self.items.len();
        self.items.push(
            MenuItem::new(mochi_i18n::text("app.common.confirm"), template.clone()).disabled(true),
        );
        let system_picker_index = config.system_picker.map(|sys_action| {
            let idx = self.items.len();
            self.items.push(
                MenuItem::new(
                    mochi_i18n::text("ui.color_palette.system_picker"),
                    sys_action,
                )
                .icon(Icon::PALETTE),
            );
            idx
        });

        let mut input = TextField::new("#RRGGBB");
        input.style = TextStyle::Label;
        if let Some(color) = current {
            input.set_text(&format!("#{color:06X}"));
        }
        let show_recent_section =
            config.show_recent_section || max_cols == 10 || !recent_indices.is_empty();
        self.search = Some(input);
        self.color_palette = Some(ColorPalette {
            current,
            default_swatch: config.default_swatch,
            preset_indices,
            recent_indices,
            show_recent_section,
            custom_index,
            system_picker_index,
            template,
            action,
            custom_open: false,
            more_hovered: false,
            more_focused: false,
            input_focused: false,
        });
        self.hover = self.items.iter().position(|item| item.checked);
        self.color_input_changed();
        self.constrain_to_viewport(viewport);
    }

    fn is_ten_column_matrix(&self) -> bool {
        self.color_palette
            .as_ref()
            .is_some_and(|p| p.preset_indices.len() >= 50 && p.preset_indices.len() % 10 == 0)
    }

    fn palette_cell_size(&self) -> f32 {
        if self.is_ten_column_matrix() {
            20.0
        } else {
            24.0
        }
    }

    fn palette_target_width(&self) -> f32 {
        if self.is_ten_column_matrix() {
            // 12 + 10 * 20 + 9 * 4 + 12 = 260
            260.0
        } else {
            // 12 + 8 * 24 + 7 * 4 + 12 = 244
            244.0
        }
    }

    fn color_columns_for_width(&self, width: f32) -> usize {
        let cell = self.palette_cell_size();
        let max_cols = if self.is_ten_column_matrix() { 10 } else { 8 };
        (((width - PAD_X * 2.0 + GAP) / (cell + GAP)).floor() as usize).clamp(1, max_cols)
    }

    fn color_columns(&self) -> usize {
        self.color_columns_for_width(self.rect.width())
    }

    fn color_rows(&self) -> Vec<usize> {
        let Some(palette) = self.color_palette.as_ref() else {
            return Vec::new();
        };
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                (item.color.is_none()
                    && i != palette.custom_index
                    && Some(i) != palette.system_picker_index)
                    .then_some(i)
            })
            .collect()
    }

    fn preset_grid_height_for(&self, columns: usize) -> f32 {
        let Some(palette) = self.color_palette.as_ref() else {
            return 0.0;
        };
        let cell = self.palette_cell_size();
        let rows = palette.preset_indices.len().div_ceil(columns);
        if rows == 0 {
            return 0.0;
        }
        let extra = if self.is_ten_column_matrix() && rows >= 2 && columns == 10 {
            MONO_ROW_GAP - GAP
        } else {
            0.0
        };
        rows as f32 * (cell + GAP) - GAP + extra
    }

    fn preset_cell_offset_y(&self, row: usize, columns: usize) -> f32 {
        let cell = self.palette_cell_size();
        let extra = if self.is_ten_column_matrix() && row >= 1 && columns == 10 {
            MONO_ROW_GAP - GAP
        } else {
            0.0
        };
        row as f32 * (cell + GAP) + extra
    }

    fn recent_section_height(&self, columns: usize) -> f32 {
        let Some(palette) = self.color_palette.as_ref() else {
            return 0.0;
        };
        if !palette.show_recent_section {
            return 0.0;
        }
        let cell = self.palette_cell_size();
        let rows = palette.recent_indices.len().div_ceil(columns).max(1);
        12.0 + SECTION_LABEL_H + 6.0 + rows as f32 * (cell + GAP) - GAP
    }

    fn footer_height(&self) -> f32 {
        let Some(palette) = self.color_palette.as_ref() else {
            return 0.0;
        };
        let mut h = 10.0 + 1.0 + 4.0 + ROW; // divider + "更多颜色" row
        if palette.custom_open {
            h += 6.0 + INPUT;
            if palette.system_picker_index.is_some() {
                h += 4.0 + 30.0;
            }
        }
        h
    }

    fn layout_height_for(&self, columns: usize) -> f32 {
        let top_rows = self.color_rows().len() as f32 * ROW;
        4.0 + top_rows
            + 8.0
            + self.preset_grid_height_for(columns)
            + self.recent_section_height(columns)
            + self.footer_height()
            + 4.0
    }

    pub(super) fn color_palette_content_height(&self) -> f32 {
        self.layout_height_for(self.color_columns())
    }

    pub(super) fn color_palette_dimensions(&self, viewport: Rect) -> (f32, f32) {
        let bounds = Self::viewport_bounds(viewport);
        let width = self
            .palette_target_width()
            .max(self.minimum_width)
            .min(bounds.width().max(0.0));
        let columns = self.color_columns_for_width(width);
        let height = (self.layout_height_for(columns) + 8.0).min(bounds.height().max(0.0));
        (width, height)
    }

    fn color_grid_top(&self) -> f32 {
        self.rect.top + 8.0 - self.scroll + self.color_rows().len() as f32 * ROW + 8.0
    }

    fn recent_section_top(&self) -> f32 {
        let columns = self.color_columns();
        self.color_grid_top() + self.preset_grid_height_for(columns) + 12.0
    }

    fn divider_y(&self) -> f32 {
        let columns = self.color_columns();
        self.color_grid_top()
            + self.preset_grid_height_for(columns)
            + self.recent_section_height(columns)
            + 10.0
    }

    pub(super) fn color_more_rect(&self) -> Option<Rect> {
        self.color_palette.as_ref()?;
        let top = self.divider_y() + 5.0;
        Some(Rect::new(
            self.rect.left + 8.0,
            top,
            self.rect.right - 8.0,
            top + ROW,
        ))
    }

    pub(super) fn color_input_rect(&self) -> Option<Rect> {
        let palette = self.color_palette.as_ref()?;
        if !palette.custom_open {
            return None;
        }
        let more = self.color_more_rect()?;
        let top = more.bottom + 6.0;
        Some(Rect::new(
            self.rect.left + 40.0,
            top,
            (self.rect.right - 50.0).max(self.rect.left + 40.0),
            top + INPUT,
        ))
    }

    fn color_preview_swatch_rect(&self) -> Option<Rect> {
        let input = self.color_input_rect()?;
        Some(Rect::from_size(
            self.rect.left + 12.0,
            input.top + (INPUT - 22.0) * 0.5,
            22.0,
            22.0,
        ))
    }

    pub(super) fn set_color_more_hover(&mut self, x: f32, y: f32) -> bool {
        let hovered = self
            .color_more_rect()
            .is_some_and(|r| r.contains(x, y) && self.list_rect().contains(x, y));
        let Some(palette) = self.color_palette.as_mut() else {
            return false;
        };
        let changed = palette.more_hovered != hovered;
        palette.more_hovered = hovered;
        if hovered {
            palette.more_focused = false;
        }
        changed
    }

    pub(super) fn color_palette_item_rects(&self) -> Vec<(usize, Rect)> {
        let Some(palette) = self.color_palette.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(self.items.len());
        for (row, index) in self.color_rows().into_iter().enumerate() {
            let top = self.rect.top + 8.0 - self.scroll + row as f32 * ROW;
            out.push((
                index,
                Rect::new(self.rect.left + 8.0, top, self.rect.right - 8.0, top + ROW),
            ));
        }
        let columns = self.color_columns();
        let cell = self.palette_cell_size();
        let grid_top = self.color_grid_top();
        for (position, &index) in palette.preset_indices.iter().enumerate() {
            let col = position % columns;
            let row = position / columns;
            out.push((
                index,
                Rect::from_size(
                    self.rect.left + PAD_X + col as f32 * (cell + GAP),
                    grid_top + self.preset_cell_offset_y(row, columns),
                    cell,
                    cell,
                ),
            ));
        }
        if palette.show_recent_section {
            let recent_swatches_top = self.recent_section_top() + SECTION_LABEL_H + 6.0;
            for (position, &index) in palette.recent_indices.iter().enumerate() {
                let col = position % columns;
                let row = position / columns;
                out.push((
                    index,
                    Rect::from_size(
                        self.rect.left + PAD_X + col as f32 * (cell + GAP),
                        recent_swatches_top + row as f32 * (cell + GAP),
                        cell,
                        cell,
                    ),
                ));
            }
        }
        if palette.custom_open {
            if let Some(input) = self.color_input_rect() {
                out.push((
                    palette.custom_index,
                    Rect::from_size(self.rect.right - 44.0, input.top, 32.0, INPUT),
                ));
                if let Some(sys_index) = palette.system_picker_index {
                    let sys_top = input.bottom + 4.0;
                    out.push((
                        sys_index,
                        Rect::new(
                            self.rect.left + 8.0,
                            sys_top,
                            self.rect.right - 8.0,
                            sys_top + 30.0,
                        ),
                    ));
                }
            }
        }
        out
    }

    /// Focus custom input or toggle "更多颜色" without changing document selection behind popup.
    pub fn input_click(&mut self, x: f32, y: f32) -> bool {
        self.input_click_in(x, y, Rect::from_size(0.0, 0.0, 4096.0, 4096.0))
    }

    pub fn input_click_in(&mut self, x: f32, y: f32, viewport: Rect) -> bool {
        if let Some(child) = self.submenu.as_deref_mut() {
            if child.contains_tree(x, y) {
                return child.input_click_in(x, y, viewport);
            }
        }
        if self
            .color_more_rect()
            .is_some_and(|r| r.contains(x, y) && self.list_rect().contains(x, y))
        {
            let now_open = if let Some(palette) = self.color_palette.as_mut() {
                palette.custom_open = !palette.custom_open;
                palette.input_focused = palette.custom_open;
                palette.more_focused = false;
                palette.custom_open
            } else {
                false
            };
            if now_open {
                if let Some(field) = self.search.as_mut() {
                    field.select_all();
                }
                if let Some(custom_idx) = self.color_palette.as_ref().map(|p| p.custom_index) {
                    self.hover = Some(custom_idx);
                }
            }
            self.constrain_to_viewport(viewport);
            if now_open {
                self.scroll = self.max_scroll();
            }
            return true;
        }
        let hit = self
            .search_rect()
            .filter(|rect| rect.contains(x, y) && self.rect.contains(x, y));
        if let Some(palette) = self.color_palette.as_mut() {
            palette.input_focused = hit.is_some();
        }
        if let (Some(rect), Some(field)) = (hit, self.search.as_mut()) {
            field.click(x - rect.left - 12.0, false);
            return true;
        }
        false
    }

    pub(super) fn color_input_changed(&mut self) {
        let Some(palette) = self.color_palette.as_ref() else {
            return;
        };
        let color = self
            .search
            .as_ref()
            .and_then(|field| parse_hex(field.text()));
        let item = &mut self.items[palette.custom_index];
        item.disabled = color.is_none();
        if let Some(color) = color {
            item.action = (palette.action)(&palette.template, color);
        }
    }

    fn all_swatch_indices(&self) -> Vec<usize> {
        let Some(palette) = self.color_palette.as_ref() else {
            return Vec::new();
        };
        let mut indices = palette.preset_indices.clone();
        indices.extend(palette.recent_indices.iter().copied());
        indices
    }

    pub(super) fn move_color_selection(&mut self, delta: i32) {
        let mut enabled = self.color_rows();
        enabled.extend(self.all_swatch_indices());
        if let Some(palette) = self.color_palette.as_ref() {
            if palette.custom_open {
                if let Some(sys) = palette.system_picker_index {
                    enabled.push(sys);
                }
            }
        }
        enabled.retain(|index| !self.items[*index].disabled);
        if enabled.is_empty() {
            return;
        }
        let index = self
            .hover
            .and_then(|index| enabled.iter().position(|candidate| *candidate == index));
        let next = index
            .map(|index| (index as i32 + delta).rem_euclid(enabled.len() as i32) as usize)
            .unwrap_or(if delta < 0 { enabled.len() - 1 } else { 0 });
        self.hover = Some(enabled[next]);
        if let Some(palette) = self.color_palette.as_mut() {
            palette.input_focused = false;
            palette.more_focused = false;
        }
        self.reveal_color_selection();
    }

    /// Returns true when the palette consumed a key; Enter continues through action dispatch.
    pub fn color_palette_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        self.color_palette_key_in(key, shift, ctrl, Rect::from_size(0.0, 0.0, 4096.0, 4096.0))
    }

    pub fn color_palette_key_in(
        &mut self,
        key: u16,
        shift: bool,
        ctrl: bool,
        viewport: Rect,
    ) -> bool {
        if let Some(child) = self.submenu.as_deref_mut() {
            return child.color_palette_key_in(key, shift, ctrl, viewport);
        }
        if self.color_palette.is_none() {
            return false;
        }
        if key == 9 && !ctrl {
            let focus_input = {
                let palette = self.color_palette.as_mut().unwrap();
                if !palette.custom_open {
                    palette.custom_open = true;
                    palette.input_focused = true;
                } else {
                    palette.input_focused = !palette.input_focused;
                }
                palette.more_focused = false;
                palette.input_focused
            };
            self.constrain_to_viewport(viewport);
            if focus_input {
                if let Some(field) = self.search.as_mut() {
                    field.select_all();
                }
                let custom_index = self.color_palette.as_ref().unwrap().custom_index;
                self.hover = Some(custom_index);
                self.scroll = self.max_scroll();
            } else {
                self.hover = self.items.iter().position(|item| item.checked).or(Some(0));
                self.reveal_color_selection();
            }
            return true;
        }
        if self.color_palette.as_ref().is_some_and(|p| p.more_focused)
            && (key == 13 || (key == 0x27 && !ctrl))
        {
            if let Some(palette) = self.color_palette.as_mut() {
                palette.custom_open = !palette.custom_open;
                palette.input_focused = palette.custom_open;
                palette.more_focused = !palette.custom_open;
            }
            self.constrain_to_viewport(viewport);
            if self.color_palette.as_ref().is_some_and(|p| p.input_focused) {
                if let Some(field) = self.search.as_mut() {
                    field.select_all();
                }
                self.hover = Some(self.color_palette.as_ref().unwrap().custom_index);
                self.scroll = self.max_scroll();
            }
            return true;
        }
        if self.color_palette.as_ref().is_some_and(|p| p.input_focused) {
            if key == 13 {
                self.hover = Some(self.color_palette.as_ref().unwrap().custom_index);
                return false;
            }
            if let Some(field) = self.search.as_mut() {
                field.key(key, shift, ctrl);
            }
            self.color_input_changed();
            return true;
        }
        let columns = self.color_columns();
        if key == 0x26 || key == 0x28 {
            let colors = self.all_swatch_indices();
            let rows = self.color_rows();
            let more_focused = self.color_palette.as_ref().is_some_and(|p| p.more_focused);
            if more_focused {
                if key == 0x26 {
                    if let Some(palette) = self.color_palette.as_mut() {
                        palette.more_focused = false;
                    }
                    self.hover = colors.last().copied().or_else(|| rows.last().copied());
                } else if let Some(sys) = self
                    .color_palette
                    .as_ref()
                    .filter(|p| p.custom_open)
                    .and_then(|p| p.system_picker_index)
                {
                    if let Some(palette) = self.color_palette.as_mut() {
                        palette.more_focused = false;
                    }
                    self.hover = Some(sys);
                }
                self.reveal_color_selection();
                return true;
            }
            let position = self
                .hover
                .and_then(|selected| colors.iter().position(|index| *index == selected));
            if key == 0x26 {
                self.hover = position
                    .and_then(|position| {
                        position
                            .checked_sub(columns)
                            .and_then(|index| colors.get(index).copied())
                    })
                    .or_else(|| rows.last().copied());
            } else if let Some(position) = position {
                if let Some(&next) = colors.get(position + columns) {
                    self.hover = Some(next);
                } else {
                    self.hover = None;
                    if let Some(palette) = self.color_palette.as_mut() {
                        palette.more_focused = true;
                    }
                }
            } else {
                self.hover = colors.first().copied();
            }
            self.reveal_color_selection();
            return true;
        }
        let delta = match key {
            0x25 if !ctrl => -1,
            0x27 if !ctrl => 1,
            0x24 => {
                self.hover = None;
                1
            }
            0x23 => {
                self.hover = None;
                -1
            }
            _ => return false,
        };
        self.move_color_selection(delta);
        true
    }

    fn reveal_color_selection(&mut self) {
        let target = if self.color_palette.as_ref().is_some_and(|p| p.more_focused) {
            self.color_more_rect()
        } else {
            self.hover.and_then(|index| self.item_rect(index))
        };
        if let Some(rect) = target {
            let body = self.list_rect();
            if rect.top < body.top {
                self.scroll -= body.top - rect.top;
            }
            if rect.bottom > body.bottom {
                self.scroll += rect.bottom - body.bottom;
            }
            self.scroll = ScrollState::from_max(self.max_scroll()).clamp(self.scroll);
        }
    }

    pub(super) fn paint_color_palette(&self, list: &mut DrawList, p: &Palette) {
        paint_menu_surface(list, self.rect, p);
        list.push_clip(self.list_rect());
        let palette = self.color_palette.as_ref().unwrap();
        let swatch_radius = if self.is_ten_column_matrix() {
            3.0
        } else {
            4.0
        };

        for (index, rect) in self.color_palette_item_rects() {
            let item = &self.items[index];
            let hovered = self.hover == Some(index) && !item.disabled;
            if let Some(color) = item.color {
                list.rounded_rect(rect, swatch_radius, color);
                // Crisp subtle border only where needed (pale swatches on light surface, dark swatches on dark surface).
                if theme::contrast(color, p.surface) < 1.32 {
                    list.rounded_border(rect, swatch_radius, p.border);
                } else {
                    list.rounded_border(rect, swatch_radius, theme::mix(p.foreground, color, 0.06));
                }
                if hovered {
                    list.rounded_border(
                        Rect::new(
                            rect.left - 2.0,
                            rect.top - 2.0,
                            rect.right + 2.0,
                            rect.bottom + 2.0,
                        ),
                        swatch_radius + 2.0,
                        p.focus_ring(),
                    );
                }
                if item.checked || palette.current == Some(color) {
                    let ink =
                        if theme::contrast(color, 0xFFFFFF) >= theme::contrast(color, 0x111111) {
                            0xFFFFFF
                        } else {
                            0x111111
                        };
                    list.icon_centered(rect, Icon::CHECK, 12.0, ink);
                }
            } else if index == palette.custom_index {
                list.rounded_rect(
                    rect,
                    5.0,
                    if hovered {
                        p.hover_background()
                    } else {
                        p.surface_muted
                    },
                );
                list.rounded_border(rect, 5.0, p.border);
                list.icon_centered(
                    rect,
                    Icon::CHECK,
                    15.0,
                    if item.disabled { p.muted } else { p.foreground },
                );
            } else if Some(index) == palette.system_picker_index {
                if hovered {
                    list.hover_fill(rect, 5.0, p);
                }
                list.icon_centered(
                    Rect::new(rect.left + 8.0, rect.top, rect.left + 24.0, rect.bottom),
                    Icon::PALETTE,
                    14.0,
                    p.muted,
                );
                list.text_aligned(
                    Rect::new(rect.left + 28.0, rect.top, rect.right - 8.0, rect.bottom),
                    &item.label,
                    TextStyle::Caption,
                    p.foreground,
                    Align::Leading,
                );
            } else {
                // Top "默认" reset row with left swatch aligned with column 0.
                if hovered {
                    list.hover_fill(rect, 6.0, p);
                }
                let sw_size = self.palette_cell_size();
                let swatch = Rect::from_size(
                    self.rect.left + PAD_X,
                    rect.top + (rect.height() - sw_size) * 0.5,
                    sw_size,
                    sw_size,
                );
                match palette.default_swatch {
                    DefaultSwatch::Solid => {
                        list.rounded_rect(swatch, swatch_radius, p.foreground);
                    }
                    DefaultSwatch::ClearFill => {
                        list.rounded_rect(swatch, swatch_radius, p.surface);
                        list.rounded_border(swatch, swatch_radius, p.border_strong());
                        list.polyline(
                            vec![
                                (swatch.left + 3.5, swatch.bottom - 3.5),
                                (swatch.right - 3.5, swatch.top + 3.5),
                            ],
                            p.danger,
                            1.4,
                        );
                    }
                }
                list.text_aligned(
                    Rect::new(swatch.right + 8.0, rect.top, rect.right - 26.0, rect.bottom),
                    &item.label,
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                );
                if item.checked {
                    list.icon_centered(
                        Rect::new(rect.right - 22.0, rect.top, rect.right - 6.0, rect.bottom),
                        Icon::CHECK,
                        14.0,
                        p.accent_text(),
                    );
                }
            }
        }

        // "最近使用自定义颜色" section
        if palette.show_recent_section {
            let label_top = self.recent_section_top();
            list.text_aligned(
                Rect::new(
                    self.rect.left + PAD_X,
                    label_top,
                    self.rect.right - PAD_X,
                    label_top + SECTION_LABEL_H,
                ),
                mochi_i18n::text("ui.color_palette.recent_custom"),
                TextStyle::Tiny,
                p.muted,
                Align::Leading,
            );
            if palette.recent_indices.is_empty() {
                let empty_top = label_top + SECTION_LABEL_H + 6.0;
                let cell = self.palette_cell_size();
                list.text_aligned(
                    Rect::new(
                        self.rect.left + PAD_X,
                        empty_top,
                        self.rect.right - PAD_X,
                        empty_top + cell,
                    ),
                    mochi_i18n::text("ui.color_palette.empty_recent"),
                    TextStyle::Tiny,
                    theme::mix(p.muted, p.surface, 0.68),
                    Align::Leading,
                );
            }
        }

        // Bottom divider + "更多颜色" row
        let div_y = self.divider_y();
        list.hline(self.rect.left + 8.0, self.rect.right - 8.0, div_y, p.border);
        if let Some(more) = self.color_more_rect() {
            if palette.more_hovered || palette.more_focused {
                list.hover_fill(more, 6.0, p);
                if palette.more_focused {
                    list.rounded_border(more, 6.0, p.focus_ring());
                }
            }
            let wheel = Rect::from_size(
                self.rect.left + PAD_X + 1.0,
                more.top + (more.height() - 18.0) * 0.5,
                18.0,
                18.0,
            );
            paint_rainbow_wheel(list, wheel, p);
            list.text_aligned(
                Rect::new(wheel.right + 8.0, more.top, more.right - 22.0, more.bottom),
                mochi_i18n::text("ui.color_palette.more_colors"),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
            );
            list.icon_centered(
                Rect::new(more.right - 20.0, more.top, more.right - 6.0, more.bottom),
                if palette.custom_open {
                    Icon::CHEVRON_DOWN
                } else {
                    Icon::CHEVRON_RIGHT
                },
                13.0,
                p.muted,
            );
        }

        // Expanded custom HEX input + live preview swatch
        if palette.custom_open {
            if let Some(preview) = self.color_preview_swatch_rect() {
                let parsed = self
                    .search
                    .as_ref()
                    .and_then(|field| parse_hex(field.text()))
                    .or(palette.current);
                if let Some(color) = parsed {
                    list.rounded_rect(preview, 4.0, color);
                } else {
                    list.rounded_rect(preview, 4.0, p.surface_muted);
                }
                list.rounded_border(preview, 4.0, p.border_strong());
            }
            if let (Some(field), Some(rect)) = (&self.search, self.color_input_rect()) {
                let mut field = field.clone();
                field.paint(list, rect, palette.input_focused, p, FieldLook::dialog(p));
            }
        }

        list.pop_clip();
        if let Some(bar) = self.scrollbar_bar() {
            self.scrollbar.paint(list, &[((), bar)], p);
        }
        if let Some(child) = &self.submenu {
            child.paint(list, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn action(_: &u32, color: u32) -> u32 {
        color
    }
    fn palette(view: Rect) -> Menu<u32> {
        let mut items = vec![MenuItem::new("Default", 0)];
        items.extend((1..=24).map(|color| {
            MenuItem::new(format!("#{color:06X}"), color)
                .color(color)
                .checked(color == 9)
        }));
        Menu::open_at(items, 760.0, 580.0, view).with_color_palette(Some(9), action, view)
    }

    #[test]
    fn palette_grid_and_more_colors_drawer_use_shared_placement_and_hit_testing() {
        let view = Rect::from_size(0.0, 0.0, 800.0, 600.0);
        let mut menu = palette(view);
        assert!(menu.rect.right <= 792.0 && menu.rect.bottom <= 592.0);
        let first = menu.item_rect(1).unwrap();
        let next_row = menu.item_rect(9).unwrap();
        assert_eq!(first.left, next_row.left);
        assert_eq!(next_row.top - first.top, 24.0 + GAP);
        assert_eq!(menu.hit(first.left + 12.0, first.top + 12.0), Some(1));
        assert!(menu.search_rect().is_none(), "collapsed by default");

        let more = menu.color_more_rect().unwrap();
        assert!(menu.input_click_in(more.left + 16.0, more.top + 12.0, view));
        assert!(menu.search_rect().unwrap().intersect(&first).is_empty());
    }

    #[test]
    fn seventy_swatch_matrix_uses_ten_columns_separated_monochrome_and_recent_colors() {
        let view = Rect::from_size(0.0, 0.0, 900.0, 700.0);
        let mut items = vec![MenuItem::new("默认", 0)];
        items.extend(
            (1..=70).map(|color| MenuItem::new(format!("#{color:06X}"), color).color(color)),
        );
        let menu = Menu::open_at(items, 120.0, 80.0, view).with_color_palette_config(
            Some(0x123456),
            action,
            ColorPaletteConfig {
                default_swatch: DefaultSwatch::ClearFill,
                recent_colors: vec![0xABCDEF, 0x654321],
                show_recent_section: true,
                system_picker: Some(999),
            },
            view,
        );
        assert_eq!(menu.rect.width(), 260.0);
        let mono = menu.item_rect(1).unwrap();
        let hue_row = menu.item_rect(11).unwrap();
        let tint_row = menu.item_rect(21).unwrap();
        assert_eq!(mono.left, hue_row.left);
        assert_eq!(hue_row.top - mono.top, 20.0 + MONO_ROW_GAP);
        assert_eq!(tint_row.top - hue_row.top, 20.0 + GAP);
        // Active custom color 0x123456 is automatically surfaced and checked in Recent Custom Colors.
        assert!(menu
            .items
            .iter()
            .any(|item| item.color == Some(0x123456) && item.checked));
    }

    #[test]
    fn palette_keyboard_and_custom_hex_keep_actions_on_the_same_menu() {
        let view = Rect::from_size(0.0, 0.0, 800.0, 600.0);
        let mut menu = palette(view);
        assert!(menu.color_palette_key_in(0x27, false, false, view));
        assert_eq!(menu.hover, Some(10));
        assert!(menu.color_palette_key_in(0x26, false, false, view));
        assert_eq!(menu.hover, Some(2));
        assert!(menu.color_palette_key_in(0x26, false, false, view));
        assert_eq!(menu.hover, Some(0));
        assert!(menu.color_palette_key_in(0x28, false, false, view));
        assert_eq!(menu.hover, Some(1));
        assert!(menu.color_palette_key_in(9, false, false, view));
        menu.search_mut().unwrap().set_text("#abc");
        menu.search_changed();
        assert!(!menu.color_palette_key_in(13, false, false, view));
        let item = &menu.items[menu.hover.unwrap()];
        assert_eq!(item.action, 0xAABBCC);
        assert!(!item.disabled);
        menu.search_mut().unwrap().set_text("#not-a-color");
        menu.search_changed();
        assert!(menu.items[menu.hover.unwrap()].disabled);
    }
}
