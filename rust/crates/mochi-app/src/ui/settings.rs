//! 控件由 app_settings 描述表生成；新增设置应修改注册表。

use crate::ui::interaction::{hit_region, HitList, ScrollState};
mod paint;
#[cfg(test)]
mod tests;

use mochi_core::app_settings::{self, SettingDescriptor, SettingValue, SettingValueType};

use super::draw::TextStyle;
use super::icons::Icon;
use super::layout::Rect;
use super::overlay_scrollbar::{Axis as ScrollAxis, Bar as Scrollbar};
use super::text;
use super::widgets::TextField;

pub use paint::{
    paint_close_button, paint_content, paint_nav, paint_search_bar, paint_subpage_header,
};

/// 原生设置分页。
pub const TABS: &[(&str, &str, Icon)] = &[
    ("general", "settings.tabs.general", Icon::SETTINGS),
    ("web-clipper", "settings.tabs.web-clipper", Icon::BOOK_OPEN),
    ("notifications", "settings.tabs.notifications", Icon::BELL),
    ("shortcuts", "settings.tabs.shortcuts", Icon::KEYBOARD),
    (
        "version-history",
        "settings.tabs.version-history",
        Icon::HISTORY,
    ),
    (
        "customization",
        "settings.tabs.customization",
        Icon::PALETTE,
    ),
    ("ai", "settings.tabs.ai", Icon::SPARKLES),
    ("cloud-sync", "settings.tabs.cloud-sync", Icon::REFRESH_CW),
    ("plugins", "settings.tabs.plugins", Icon::BLOCKS),
];

/// 自定义设置页的分区：键与对应的文案键。
pub const CUSTOMIZATION_SECTIONS: &[(&str, &str)] = &[
    ("appearance", "settings.sections.appearance"),
    ("interface", "settings.sections.interface"),
    ("theme-colors", "settings.sections.theme-colors"),
    ("navigation", "settings.sections.navigation"),
    ("area-backgrounds", "settings.sections.area-backgrounds"),
    ("sidebar", "settings.sections.sidebar"),
    ("tabs", "settings.sections.tabs"),
    ("editor-layout", "settings.sections.editor-layout"),
    ("typography", "settings.sections.typography"),
    ("headings", "settings.sections.headings"),
    ("code", "settings.sections.code"),
    ("tables", "settings.sections.tables"),
    ("lists", "settings.sections.lists"),
    ("blockquote", "settings.sections.blockquote"),
    ("spacing", "settings.sections.spacing"),
    ("outline", "settings.sections.outline"),
    ("assistant", "settings.sections.assistant"),
    ("dashboard", "settings.sections.dashboard"),
    ("schedule", "settings.sections.schedule"),
    ("canvas", "settings.sections.canvas"),
    ("script-security", "settings.sections.script-security"),
    ("context-menus", "settings.sections.context-menus"),
];

/// 快捷键设置的两张表：可改的全局快捷键和固定的编辑器快捷键。
pub const GLOBAL_SHORTCUTS: &[(&str, &str, &str)] = &[
    (
        "Ctrl+P",
        "settings.shortcuts.quickOpen",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Ctrl+Shift+P",
        "settings.shortcuts.commandPalette",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Ctrl+Shift+F",
        "settings.shortcuts.globalSearch",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Alt+ArrowLeft",
        "settings.shortcuts.tabBack",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Alt+ArrowRight",
        "settings.shortcuts.tabForward",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Ctrl+Alt+S",
        "settings.shortcuts.openSchedule",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Ctrl+Alt+D",
        "settings.shortcuts.openDashboard",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Ctrl+Shift+L",
        "settings.shortcuts.toggleDarkMode",
        "settings.shortcutCategories.view",
    ),
    (
        "Ctrl+S",
        "settings.shortcuts.saveFile",
        "settings.shortcutCategories.file",
    ),
    (
        "Ctrl+O",
        "settings.shortcuts.openWorkspace",
        "settings.shortcutCategories.file",
    ),
    (
        "Ctrl+N",
        "settings.shortcuts.newFile",
        "settings.shortcutCategories.file",
    ),
    (
        "Ctrl+Shift+N",
        "settings.shortcuts.newWindow",
        "settings.shortcutCategories.file",
    ),
    (
        "Ctrl+W",
        "settings.shortcuts.closeTab",
        "settings.shortcutCategories.file",
    ),
    (
        "Ctrl+Tab",
        "settings.shortcuts.nextTab",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Ctrl+Shift+Tab",
        "settings.shortcuts.previousTab",
        "settings.shortcutCategories.navigation",
    ),
    (
        "Ctrl+J",
        "settings.shortcuts.toggleAiPanel",
        "settings.shortcutCategories.view",
    ),
    (
        "Ctrl+\\",
        "settings.shortcuts.toggleSidebar",
        "settings.shortcutCategories.view",
    ),
    (
        "Ctrl+Shift+C",
        "settings.shortcuts.applyLastFontColor",
        "settings.shortcutCategories.editor",
    ),
    (
        "Alt+Shift+C",
        "settings.shortcuts.applyLastBackgroundColor",
        "settings.shortcutCategories.editor",
    ),
    (
        "Ctrl+Shift+E",
        "settings.shortcuts.toggleSourceMode",
        "settings.shortcutCategories.editor",
    ),
    (
        "Ctrl+Shift+Space",
        "settings.shortcuts.quickCapture",
        "settings.shortcutCategories.global",
    ),
];
pub const EDITOR_SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+Shift+Enter", "settings.shortcuts.insertBlockAbove"),
    ("Ctrl+Enter", "settings.shortcuts.insertBlockBelow"),
    ("Ctrl+B", "settings.shortcuts.bold"),
    ("Ctrl+I", "settings.shortcuts.italic"),
    ("Ctrl+U", "settings.shortcuts.underline"),
    ("Ctrl+Shift+X", "settings.shortcuts.strikethrough"),
    ("Ctrl+E", "settings.shortcuts.inlineCode"),
    ("Ctrl+Alt+1", "settings.shortcuts.heading1"),
    ("Ctrl+Alt+2", "settings.shortcuts.heading2"),
    ("Ctrl+Alt+3", "settings.shortcuts.heading3"),
    ("Ctrl+Alt+4", "settings.shortcuts.heading4"),
    ("Ctrl+Alt+5", "settings.shortcuts.heading5"),
    ("Ctrl+Alt+6", "settings.shortcuts.heading6"),
    ("Ctrl+Shift+8", "settings.shortcuts.bulletedList"),
    ("Ctrl+Shift+9", "settings.shortcuts.numberedList"),
    ("Ctrl+Shift+7", "settings.shortcuts.taskList"),
    ("Ctrl+Shift+B", "settings.shortcuts.codeBlock"),
    ("Ctrl+Shift+>", "settings.shortcuts.quoteBlock"),
    ("Ctrl+Z", "settings.shortcuts.undo"),
    ("Ctrl+Shift+Z", "settings.shortcuts.redo"),
    ("Ctrl+Space", "settings.shortcuts.triggerInlineCompletion"),
    ("Tab", "settings.shortcuts.acceptInlineCompletion"),
    ("Ctrl+L", "settings.shortcuts.acceptCompletionLine"),
    ("Ctrl+K", "settings.shortcuts.acceptCompletionCharacter"),
    ("Esc", "settings.shortcuts.cancelInlineCompletion"),
];

pub fn tab_label(id: &str) -> &'static str {
    if id == "web-clipper" && mochi_core::distribution::is_store() {
        return mochi_i18n::text("settings.tabs.web-clipper.storeUnsupported");
    }
    TABS.iter()
        .find(|(t, _, _)| *t == id)
        .map(|(_, key, _)| mochi_i18n::text(key))
        .unwrap_or_else(|| mochi_i18n::text("settings.tabs.unknown"))
}

pub fn customization_section_for(d: &SettingDescriptor) -> &str {
    if d.category == "background"
        || matches!(
            d.key.as_str(),
            "appearance.navigationBackground"
                | "appearance.sidebarBackground"
                | "appearance.mainBackground"
                | "appearance.aiPanelBackground"
                | "appearance.areaBackgroundOpacity"
        )
    {
        "area-backgrounds"
    } else {
        d.ui_section.as_deref().unwrap_or("appearance")
    }
}

pub fn is_customization_section(id: &str) -> bool {
    CUSTOMIZATION_SECTIONS
        .iter()
        .any(|(section, _)| *section == id)
}

#[allow(clippy::type_complexity)]
pub fn customization_groups() -> Vec<(
    &'static str,
    Vec<(&'static str, Vec<&'static SettingDescriptor>)>,
)> {
    CUSTOMIZATION_SECTIONS
        .iter()
        .map(|(section, _)| (*section, descriptors_for("customization", Some(section))))
        .collect()
}

pub fn descriptors_for(
    tab: &str,
    section: Option<&str>,
) -> Vec<(&'static str, Vec<&'static SettingDescriptor>)> {
    let mut groups: Vec<(&'static str, Vec<&'static SettingDescriptor>)> = Vec::new();
    for d in app_settings::descriptors() {
        if matches!(
            d.key.as_str(),
            super::navigation_preferences::ORDER_KEY
                | super::navigation_preferences::HIDDEN_KEY
                | super::context_menu_preferences::HIDDEN_KEY
                | super::tree_preferences::STYLES_KEY
                | "webClipper.extensionIds"
        ) {
            continue;
        }
        if d.ui_tab != tab {
            continue;
        }
        if tab == "customization" {
            let want = section.unwrap_or("appearance");
            if customization_section_for(d) != want {
                continue;
            }
            if want == "area-backgrounds" && d.key == "background.enabled" {
                continue;
            }
        }
        if tab == "ai" {
            let want = section.unwrap_or("parameters");
            let item_section = d.ui_section.as_deref().unwrap_or("parameters");
            if item_section != want {
                continue;
            }
        }
        match groups.iter_mut().find(|(c, _)| *c == d.category.as_str()) {
            Some((_, v)) => v.push(d),
            None => groups.push((d.category.as_str(), vec![d])),
        }
    }
    groups
}

pub fn matching_descriptors_for(
    tab: &str,
    section: Option<&str>,
    query: &str,
) -> Vec<(&'static str, Vec<&'static SettingDescriptor>)> {
    let query = query.trim();
    descriptors_for(tab, section)
        .into_iter()
        .filter_map(|(category, items)| {
            let items = items
                .into_iter()
                .filter(|descriptor| descriptor_matches(descriptor, query))
                .collect::<Vec<_>>();
            (!items.is_empty()).then_some((category, items))
        })
        .collect()
}

pub fn matching_descriptors(query: &str) -> Vec<(&'static str, Vec<&'static SettingDescriptor>)> {
    let mut groups: Vec<(&'static str, Vec<&'static SettingDescriptor>)> = Vec::new();
    for descriptor in app_settings::descriptors() {
        if matches!(
            descriptor.key.as_str(),
            super::navigation_preferences::ORDER_KEY
                | super::navigation_preferences::HIDDEN_KEY
                | super::context_menu_preferences::HIDDEN_KEY
                | super::tree_preferences::STYLES_KEY
        ) || !descriptor_matches(descriptor, query)
        {
            continue;
        }
        match groups
            .iter_mut()
            .find(|(category, _)| *category == descriptor.category.as_str())
        {
            Some((_, descriptors)) => descriptors.push(descriptor),
            None => groups.push((descriptor.category.as_str(), vec![descriptor])),
        }
    }
    groups
}

fn descriptor_matches(descriptor: &SettingDescriptor, query: &str) -> bool {
    if mochi_core::distribution::is_store() && descriptor.key.starts_with("webClipper.") {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    let mut searchable = format!(
        "{} {} {} {} {}",
        app_settings::label(descriptor),
        app_settings::description(descriptor).unwrap_or(""),
        descriptor.key,
        descriptor.category,
        app_settings::category_label(&descriptor.category).unwrap_or(&descriptor.category),
    );
    if descriptor.ui_tab == "customization" {
        searchable.push(' ');
        searchable.push_str(
            CUSTOMIZATION_SECTIONS
                .iter()
                .find(|(id, _)| *id == customization_section_for(descriptor))
                .map(|(_, key)| mochi_i18n::text(key))
                .unwrap_or(""),
        );
    }
    for option in descriptor.options.iter().flatten() {
        searchable.push(' ');
        searchable.push_str(option);
        searchable.push(' ');
        searchable.push_str(app_settings::option_label(descriptor, option));
    }
    searchable.to_lowercase().contains(&query.to_lowercase())
}

// ---------- 左侧导航 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavHit {
    Tab(usize),
    Section(usize),
    /// 「个性化」行右端的箭头：只展开 / 收起分区列表，不切换页面。
    ToggleCustomization,
    Scrollbar,
}

#[derive(Debug, Clone, Default)]
pub struct NavLayout {
    pub entries: Vec<(Rect, NavHit)>,
    pub scroll_area: Rect,
    pub content_height: f32,
    pub scroll: f32,
    pub scrollbar: Option<Scrollbar>,
}

impl NavLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<NavHit> {
        if !self.scroll_area.contains(x, y) {
            return None;
        }
        HitList::new(&self.entries)
            .first_at(x, y)
            .map(|(_, h)| *h)
            .or_else(|| {
                self.scrollbar
                    .is_some_and(|bar| bar.hotzone.contains(x, y))
                    .then_some(NavHit::Scrollbar)
            })
    }
    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.scroll_area.height()).max_offset()
    }
    #[cfg(test)]
    pub fn rect_of(&self, h: NavHit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&h)
    }
}

pub fn nav_layout(area: Rect, active_tab: &str, scroll: f32) -> NavLayout {
    nav_layout_with(area, active_tab, active_tab == "customization", scroll)
}

pub fn nav_layout_with(
    area: Rect,
    _active_tab: &str,
    customization_expanded: bool,
    scroll: f32,
) -> NavLayout {
    let mut out = NavLayout::default();
    if area.is_empty() {
        return out;
    }
    let top = (area.top + 68.0).min(area.bottom);
    out.scroll_area = Rect::new(area.left, top, area.right, (area.bottom - 6.0).max(top));
    let tab_height = 36.0_f32.max(TextStyle::Label.line_height() + 8.0);
    let section_height = 30.0_f32.max(TextStyle::Caption.line_height() + 6.0);
    let mut y = top;
    let x0 = area.left + 10.0;
    let x1 = (area.right - 10.0).max(x0 + 1.0);
    let packs = super::settings_values::installed_packs();
    for (i, (id, _, _)) in TABS.iter().enumerate() {
        if *id == "ai" && !packs.needs_llm_providers() {
            continue;
        }
        if *id == "customization" {
            out.entries.push((
                Rect::new((x1 - 30.0).max(x0), y, x1, y + tab_height),
                NavHit::ToggleCustomization,
            ));
        }
        out.entries
            .push((Rect::new(x0, y, x1, y + tab_height), NavHit::Tab(i)));
        y += tab_height + 3.0;
        if *id == "customization" && customization_expanded {
            y += 2.0;
            for (si, (sec_id, _)) in CUSTOMIZATION_SECTIONS.iter().enumerate() {
                if *sec_id == "assistant"
                    && !packs.supports(mochi_core::official_packs::OfficialPackId::MochiAi)
                {
                    continue;
                }
                if *sec_id == "schedule"
                    && !packs.supports(mochi_core::official_packs::OfficialPackId::Agenda)
                {
                    continue;
                }
                out.entries.push((
                    Rect::new(x0, y, x1, y + section_height),
                    NavHit::Section(si),
                ));
                y += section_height + 2.0;
            }
            y += 3.0;
        }
    }
    out.content_height = (y - top).max(0.0);
    out.scroll = ScrollState::from_max(out.max_scroll()).clamp(scroll);
    for (rect, _) in &mut out.entries {
        rect.top -= out.scroll;
        rect.bottom -= out.scroll;
    }

    out.scrollbar = Scrollbar::new(
        out.scroll_area,
        ScrollAxis::Vertical,
        out.max_scroll(),
        out.scroll,
        false,
    );
    out
}

// ---------- 右侧内容 ----------

#[derive(Debug, Clone, Default)]
pub struct ContentLayout {
    pub navigation: super::navigation_preferences::Layout,
    pub context_menus: super::context_menu_preferences::Layout,
    pub shortcuts: Vec<(Rect, usize)>,
    /// (控件矩形, 描述符在 `descriptors()` 里的下标)
    pub controls: Vec<(Rect, usize)>,
    pub body: Rect,
    pub content_height: f32,
    /// 自定义设置各分区相对于正文起点的滚动锚点。
    pub section_anchors: Vec<(&'static str, f32)>,
    /// 连续正文右侧的滚动条。零矩形表示内容不需要滚动。
    pub scrollbar_track: Rect,
    pub scrollbar_thumb: Rect,
    /// 背景图片选择/清除按钮，随「区域背景」分区一起滚动。
    pub background_buttons: Vec<(Rect, &'static str)>,
    /// 与选图按钮放在一起的背景图片开关卡片。
    pub background_panel: Rect,
    /// 设置页顶部的搜索框。
    pub search_rect: Rect,
    /// 搜索框右侧的一键清空按钮。
    pub search_clear_rect: Rect,
    /// 通用设置页的原生 Rust 更新检查按钮。
    pub update_check_rect: Rect,
    /// 通用设置页的 Windows 右键菜单快捷注入/移除按钮。
    pub shell_menu_rect: Rect,
    /// 通用设置页的一键打开 Windows「默认应用」按钮。
    pub default_apps_rect: Rect,
    /// 浏览器扩展设置页的「打开本地扩展文件夹」按钮。
    pub clipper_ext_folder_rect: Rect,
}

impl ContentLayout {
    pub fn reset_hit(&self, x: f32, y: f32) -> Option<usize> {
        if !self.body.contains(x, y) {
            return None;
        }
        hit_region(&self.controls, x, y, |(rect, _)| reset_rect(*rect)).map(|(_, index)| *index)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if !self.body.contains(x, y) {
            return None;
        }
        HitList::new(&self.controls).first_at(x, y).map(|(_, i)| *i)
    }
    pub fn control_rect(&self, index: usize) -> Option<Rect> {
        HitList::new(&self.controls).first_rect(&index)
    }
    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.body.height()).max_offset()
    }

    pub fn scrollbar_hotzone(&self) -> Rect {
        scrollbar_hotzone(self.scrollbar_track)
    }

    pub fn section_scroll(&self, section: &str) -> Option<f32> {
        self.section_anchors
            .iter()
            .find(|(id, _)| *id == section)
            .map(|(_, offset)| ScrollState::from_max(self.max_scroll()).clamp(*offset))
    }

    pub fn section_at_scroll(&self, scroll: f32) -> Option<&'static str> {
        self.section_anchors
            .iter()
            .rev()
            .find(|(_, offset)| *offset <= scroll.max(0.0) + 1.0)
            .map(|(id, _)| *id)
    }
}

pub(super) const HEADER_H: f32 = 60.0;
pub(super) const SECTION_GAP: f32 = 28.0;
pub(super) const CUSTOM_SECTION_GAP: f32 = 24.0;
pub(super) const EMPTY_SECTION_H: f32 = 44.0;
pub(super) const BACKGROUND_PANEL_TOP_GAP: f32 = 8.0;
pub(super) const BACKGROUND_PANEL_HEIGHT: f32 = 94.0;
pub(super) const BACKGROUND_PANEL_BOTTOM_GAP: f32 = 20.0;
const SCROLLBAR_MIN_THUMB: f32 = 28.0;
pub(super) const UPDATE_CARD_H: f32 = 80.0;
const MAX_CONTENT_WIDTH: f32 = 800.0;

pub(super) fn content_column(area: Rect) -> (f32, f32) {
    let pad = ((area.width() - MAX_CONTENT_WIDTH) * 0.5).max(24.0);
    let x0 = area.left + pad;
    let x1 = (area.right - pad).max(x0 + 1.0);
    (x0, x1)
}

pub fn reset_rect(control: Rect) -> Rect {
    Rect::new(
        control.left - 42.0,
        control.top,
        control.left - 8.0,
        control.bottom,
    )
}

pub(super) fn is_action_summary_setting(key: &str) -> bool {
    matches!(
        key,
        super::tree_preferences::HIDDEN_LIBRARIES_KEY
            | super::tree_preferences::MODULE_ICONS_KEY
            | mochi_core::script_security::TRUSTED_TARGETS_KEY
    )
}

pub(super) fn is_font_family_setting(key: &str) -> bool {
    crate::gfx::fonts::is_font_family_setting(key)
}

/// 在设置页以「滑块 + 数值输入框」组合呈现的数值设置项。
pub fn is_slider_setting(key: &str) -> bool {
    key == super::theme::CORNER_RADIUS_SETTING_KEY
}

/// 将滑块设置控件拆分为左侧滑块槽与右侧数值框。
pub fn slider_split(r: Rect) -> (Rect, Rect) {
    let num_w = 84.0_f32.min((r.width() * 0.42).max(56.0));
    let gap = 10.0;
    let slider_r = Rect::new(r.left, r.top, (r.right - num_w - gap).max(r.left), r.bottom);
    let num_r = Rect::new((r.right - num_w).max(r.left), r.top, r.right, r.bottom);
    (slider_r, num_r)
}

/// 根据鼠标横坐标将滑块位置换算为合法步进数值。
pub fn slider_value_from_x(d: &SettingDescriptor, slider_r: Rect, x: f32) -> f64 {
    let min = d.min.unwrap_or(0.0);
    let max = d.max.unwrap_or(super::theme::MAX_CORNER_RADIUS as f64);
    let step = d.step.unwrap_or(1.0).max(0.0001);
    let track_l = slider_r.left + 8.0;
    let track_w = (slider_r.right - 8.0 - track_l).max(1.0);
    let ratio = ((x - track_l) / track_w).clamp(0.0, 1.0) as f64;
    let raw = min + (max - min) * ratio;
    let snapped = min + ((raw - min) / step).round() * step;
    snapped.clamp(min, max)
}

fn background_image_controls(body: Rect, top: f32) -> (Rect, Rect, Vec<(Rect, &'static str)>) {
    let (x0, x1) = content_column(body);
    let panel = Rect::new(x0, top, x1, top + BACKGROUND_PANEL_HEIGHT);
    let toggle = Rect::new(x1 - 62.0, top + 16.0, x1 - 18.0, top + 40.0);
    let inner_width = (panel.width() - 36.0).max(0.0);
    let button_width = ((inner_width - 10.0).max(0.0) / 2.0).min(120.0);
    let button_top = top + 52.0;
    let button_left = x0 + 18.0;
    let buttons = vec![
        (
            Rect::new(
                button_left,
                button_top,
                button_left + button_width,
                button_top + 32.0,
            ),
            "settings.background.chooseImage",
        ),
        (
            Rect::new(
                button_left + button_width + 10.0,
                button_top,
                button_left + button_width * 2.0 + 10.0,
                button_top + 32.0,
            ),
            "settings.background.removeImage",
        ),
    ];
    (panel, toggle, buttons)
}

/// 供共享使用的预留区域；绘制和指针事件分派都使用这个矩形。
pub fn close_rect(area: Rect) -> Rect {
    Rect::from_size(area.right - 44.0, area.top + 14.0, 32.0, 32.0)
}

fn header_height(area: Rect, searchable: bool) -> f32 {
    let extra_title_height = (TextStyle::Large.line_height() - 28.0).max(0.0);
    if searchable && area.width() < 560.0 {
        106.0 + extra_title_height
    } else {
        HEADER_H + extra_title_height
    }
}

pub(super) fn large_title_height() -> f32 {
    TextStyle::Large.line_height().max(28.0)
}

pub(super) fn descriptor_group_head_height() -> f32 {
    large_title_height() + 10.0
}

pub(super) fn custom_section_head_height() -> f32 {
    large_title_height() + 10.0
}

pub(super) fn shortcut_section_head_height() -> f32 {
    large_title_height() + 10.0
}

pub(super) fn descriptor_index(d: &SettingDescriptor) -> usize {
    app_settings::descriptors()
        .iter()
        .position(|x| std::ptr::eq(x, d))
        .unwrap_or(0)
}

pub(super) fn setting_label_height() -> f32 {
    (TextStyle::Label.font_size() * (20.0 / 14.0)).max(20.0)
}

pub(super) fn description_lines(d: &SettingDescriptor, card_width: f32) -> Vec<String> {
    let Some(raw) = app_settings::description(d)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Vec::new();
    };
    let avail = (card_width - 36.0 - control_width(d) - 52.0).max(120.0);
    let wrapped = text::wrap_runs(&[text::Run::plain(raw)], TextStyle::Caption, avail);
    let mut lines: Vec<String> = wrapped
        .into_iter()
        .map(|runs| runs.into_iter().map(|r| r.text).collect::<String>())
        .filter(|s| !s.trim().is_empty())
        .collect();
    if lines.len() > 2 {
        let rest = lines[1..].join(" ");
        lines.truncate(1);
        lines.push(text::ellipsize(&rest, TextStyle::Caption, avail));
    }
    lines
}

pub(super) fn row_height_for(d: &SettingDescriptor, card_width: f32) -> f32 {
    let label_h = setting_label_height();
    match description_lines(d, card_width).len() {
        0 => (30.0 + label_h).max(50.0),
        1 => (44.0 + label_h).max(64.0),
        _ => (62.0 + label_h).max(82.0),
    }
}

pub(super) fn control_width(d: &SettingDescriptor) -> f32 {
    match d.value_type {
        SettingValueType::Boolean => 44.0,
        SettingValueType::Enum => {
            let widest = d
                .options
                .iter()
                .flatten()
                .map(|o| text::measure(&enum_option_label(d, o), TextStyle::Label))
                .fold(0.0, f32::max);
            (widest + 46.0).clamp(132.0, 224.0)
        }
        SettingValueType::Number => {
            if is_slider_setting(&d.key) {
                return 248.0;
            }
            let unit_cap = d
                .unit
                .as_ref()
                .map(|u| {
                    (text::measure(app_settings::unit(u).as_ref(), TextStyle::Caption) + 18.0)
                        .max(34.0)
                })
                .unwrap_or(0.0);
            (84.0 + unit_cap).max(116.0)
        }
        SettingValueType::String | SettingValueType::Color => {
            if d.key.starts_with("ai.externalAgentPath.") {
                320.0
            } else if is_font_family_setting(&d.key) {
                228.0
            } else if is_action_summary_setting(&d.key) {
                188.0
            } else {
                184.0
            }
        }
    }
}

pub fn restore_scroll(saved: Option<&str>, max_scroll: f32) -> f32 {
    let saved = saved
        .and_then(|raw| raw.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    ScrollState::from_max(max_scroll.max(0.0)).clamp(saved)
}

pub fn scrollbar_hotzone(track: Rect) -> Rect {
    if track.is_empty() {
        Rect::ZERO
    } else {
        Rect::new(track.left - 8.0, track.top, track.right + 5.0, track.bottom)
    }
}

pub fn scrollbar_scroll_from_pointer(
    track: Rect,
    thumb: Rect,
    max_scroll: f32,
    y: f32,
    grab_offset: f32,
) -> f32 {
    if track.is_empty() || max_scroll <= 0.0 {
        return 0.0;
    }
    let travel = (track.height() - thumb.height()).max(1.0);
    let ratio = ((y - track.top - grab_offset) / travel).clamp(0.0, 1.0);
    ScrollState::from_max(max_scroll).clamp(max_scroll * ratio)
}

pub fn scrollbar_for(body: Rect, content_height: f32, scroll: f32) -> (Rect, Rect) {
    if body.is_empty() || content_height <= body.height() + 0.5 {
        return (Rect::ZERO, Rect::ZERO);
    }
    let track = Rect::new(
        body.right - 11.0,
        body.top + 8.0,
        body.right - 5.0,
        body.bottom - 8.0,
    );
    if track.is_empty() {
        return (Rect::ZERO, Rect::ZERO);
    }
    let min_thumb = SCROLLBAR_MIN_THUMB.min(track.height());
    let thumb_height = (track.height() * body.height() / content_height)
        .max(min_thumb)
        .min(track.height());
    let range = (track.height() - thumb_height).max(0.0);
    let max_scroll = ScrollState::new(content_height, body.height()).max_offset();
    let progress = if max_scroll > 0.0 {
        (scroll / max_scroll).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let top = track.top + range * progress;
    (
        track,
        Rect::new(track.left, top, track.right, top + thumb_height),
    )
}

fn groups_height(
    groups: &[(&'static str, Vec<&'static SettingDescriptor>)],
    card_width: f32,
    show_headers: bool,
) -> f32 {
    if groups.is_empty() {
        return EMPTY_SECTION_H;
    }
    let head_h = if show_headers {
        descriptor_group_head_height()
    } else {
        0.0
    };
    groups
        .iter()
        .enumerate()
        .map(|(index, (_, items))| {
            let gap = if index == 0 { 0.0 } else { SECTION_GAP };
            gap + head_h
                + 1.0
                + items
                    .iter()
                    .map(|d| row_height_for(d, card_width) + 1.0)
                    .sum::<f32>()
        })
        .sum()
}

fn layout_group_controls(
    x0: f32,
    x1: f32,
    mut y: f32,
    groups: &[(&'static str, Vec<&'static SettingDescriptor>)],
    show_headers: bool,
    controls: &mut Vec<(Rect, usize)>,
) {
    let card_width = (x1 - x0).max(1.0);
    for (gi, (_, items)) in groups.iter().enumerate() {
        if gi > 0 {
            y += SECTION_GAP;
        }
        if show_headers {
            y += descriptor_group_head_height();
        }
        y += 1.0;
        for d in items {
            let h = row_height_for(d, card_width);
            let w = control_width(d).min((card_width - 36.0).max(44.0));
            let control_h = match d.value_type {
                SettingValueType::Boolean => 24.0,
                _ => 32.0,
            };
            let cy = y + h / 2.0;
            controls.push((
                Rect::new(
                    x1 - 18.0 - w,
                    cy - control_h / 2.0,
                    x1 - 18.0,
                    cy + control_h / 2.0,
                ),
                descriptor_index(d),
            ));
            y += h + 1.0;
        }
    }
}

pub fn content_layout(area: Rect, tab: &str, section: Option<&str>, scroll: f32) -> ContentLayout {
    content_layout_filtered(area, tab, section, scroll, "")
}

pub fn content_layout_filtered(
    area: Rect,
    tab: &str,
    section: Option<&str>,
    scroll: f32,
    query: &str,
) -> ContentLayout {
    let mut out = ContentLayout::default();
    if area.is_empty() {
        return out;
    }
    let searchable = tab != "shortcuts" && tab != "plugins";
    let body = Rect::new(
        area.left,
        area.top + header_height(area, searchable),
        area.right,
        area.bottom,
    );
    out.body = body;
    let (x0, x1) = content_column(body);
    let card_w = (x1 - x0).max(1.0);

    if searchable {
        out.search_rect = if area.width() < 560.0 {
            let top = area.top + 58.0 + (TextStyle::Large.line_height() - 28.0).max(0.0);
            Rect::new(x0, top, x1, top + 34.0)
        } else {
            let right = close_rect(area).left - 12.0;
            Rect::new(right - 268.0, area.top + 13.0, right, area.top + 47.0)
        };
        if !query.is_empty() {
            out.search_clear_rect = Rect::from_size(
                (out.search_rect.right - 28.0).max(out.search_rect.left),
                (out.search_rect.top + out.search_rect.bottom) * 0.5 - 12.0,
                24.0,
                24.0,
            );
        }
    }

    let y0 = body.top + 24.0;
    if tab == "shortcuts" || tab == "plugins" {
        out.content_height = shortcuts_height(tab);
        if tab == "shortcuts" {
            for i in 0..GLOBAL_SHORTCUTS.len() {
                let top = y0 - scroll + shortcut_section_head_height() + 1.0 + i as f32 * 45.0;
                out.shortcuts
                    .push((Rect::new(x0 + 1.0, top, x1 - 1.0, top + 44.0), i));
            }
        }
        (out.scrollbar_track, out.scrollbar_thumb) =
            scrollbar_for(body, out.content_height, scroll);
        return out;
    }

    if !query.trim().is_empty() {
        let groups = matching_descriptors(query);
        let mut y = y0 - scroll;
        layout_group_controls(x0, x1, y, &groups, true, &mut out.controls);
        y += groups_height(&groups, card_w, true) + 28.0;
        out.content_height = y + scroll - body.top;
        (out.scrollbar_track, out.scrollbar_thumb) =
            scrollbar_for(body, out.content_height, scroll);
        return out;
    }

    if tab == "customization" {
        let section_groups = customization_groups();
        let mut cursor = 0.0;
        let mut shown_sections = 0usize;
        for (section_id, _) in section_groups {
            let groups = matching_descriptors_for("customization", Some(section_id), query);
            if !query.trim().is_empty() && groups.is_empty() {
                continue;
            }
            if shown_sections > 0 {
                cursor += CUSTOM_SECTION_GAP;
            }
            shown_sections += 1;
            out.section_anchors.push((section_id, cursor));
            cursor += custom_section_head_height();
            if section_id == "area-backgrounds" {
                let panel_top = y0 + cursor - scroll + BACKGROUND_PANEL_TOP_GAP;
                let (panel, toggle, buttons) = background_image_controls(body, panel_top);
                out.background_panel = panel;
                out.background_buttons = buttons;
                if let Some(descriptor) = app_settings::descriptor("background.enabled") {
                    out.controls.push((toggle, descriptor_index(descriptor)));
                }
                cursor += BACKGROUND_PANEL_TOP_GAP
                    + BACKGROUND_PANEL_HEIGHT
                    + BACKGROUND_PANEL_BOTTOM_GAP;
            }
            if section_id == "navigation" && query.trim().is_empty() {
                out.navigation = super::navigation_preferences::layout(
                    x0,
                    x1,
                    y0 + cursor - scroll,
                    &super::navigation_preferences::Preferences::read(),
                );
                cursor += super::navigation_preferences::height();
            }
            let custom_panel = section_id == "context-menus";
            if custom_panel && query.trim().is_empty() {
                out.context_menus = super::context_menu_preferences::layout(
                    x0,
                    x1,
                    y0 + cursor - scroll,
                    &super::context_menu_preferences::Hidden::read(),
                );
                cursor += super::context_menu_preferences::height();
            }
            if groups.is_empty() {
                if !custom_panel {
                    cursor += EMPTY_SECTION_H;
                }
            } else {
                let show_headers = groups.len() > 1;
                layout_group_controls(
                    x0,
                    x1,
                    y0 + cursor - scroll,
                    &groups,
                    show_headers,
                    &mut out.controls,
                );
                cursor += groups_height(&groups, card_w, show_headers);
            }
            cursor += 24.0;
        }
        out.content_height = 24.0 + cursor;
        (out.scrollbar_track, out.scrollbar_thumb) =
            scrollbar_for(body, out.content_height, scroll);
        return out;
    }

    let mut y = y0 - scroll;
    let groups = matching_descriptors_for(tab, section, query);
    if tab == "general" {
        let btn_top = y + (UPDATE_CARD_H - 34.0) * 0.5;
        out.update_check_rect = Rect::new(x1 - 146.0, btn_top, x1 - 18.0, btn_top + 34.0);
        y += UPDATE_CARD_H + SECTION_GAP;
        if query.trim().is_empty() && !mochi_core::distribution::is_store() {
            let shell_btn_top = y + (UPDATE_CARD_H - 34.0) * 0.5;
            out.default_apps_rect =
                Rect::new(x1 - 146.0, shell_btn_top, x1 - 18.0, shell_btn_top + 34.0);
            out.shell_menu_rect = Rect::new(
                (x1 - 282.0).max(x0 + 18.0),
                shell_btn_top,
                (x1 - 154.0).max(x0 + 19.0),
                shell_btn_top + 34.0,
            );
            y += UPDATE_CARD_H + SECTION_GAP;
        }
    } else if tab == "web-clipper"
        && query.trim().is_empty()
        && !mochi_core::distribution::is_store()
    {
        let btn_top = y + (UPDATE_CARD_H - 34.0) * 0.5;
        let btn_w = (text::measure(
            mochi_i18n::text("settings.web_clipper_ext.open_folder"),
            TextStyle::Label,
        ) + 38.0)
            .clamp(140.0, 210.0);
        out.clipper_ext_folder_rect = Rect::new(
            (x1 - 18.0 - btn_w).max(x0 + 18.0),
            btn_top,
            x1 - 18.0,
            btn_top + 34.0,
        );
        y += UPDATE_CARD_H + SECTION_GAP;
    }
    layout_group_controls(x0, x1, y, &groups, true, &mut out.controls);
    y += groups_height(&groups, card_w, true) + 28.0;
    out.content_height = y + scroll - body.top;
    (out.scrollbar_track, out.scrollbar_thumb) = scrollbar_for(body, out.content_height, scroll);
    out
}

fn shortcuts_height(tab: &str) -> f32 {
    if tab == "plugins" {
        return 120.0;
    }
    24.0 + shortcut_section_head_height()
        + GLOBAL_SHORTCUTS.len() as f32 * 45.0
        + SECTION_GAP
        + shortcut_section_head_height()
        + EDITOR_SHORTCUTS.len() as f32 * 45.0
        + 28.0
}

pub fn enum_option_label(d: &SettingDescriptor, value: &str) -> String {
    app_settings::option_label(d, value).into()
}

pub fn format_setting_number(d: &SettingDescriptor, n: f64) -> String {
    if !n.is_finite() {
        return "0".into();
    }
    let integer_step = d
        .step
        .map(|s| s >= 1.0 && s.fract() == 0.0)
        .unwrap_or_else(|| matches!(d.unit.as_deref(), Some("px" | "ms" | "%")));
    if integer_step {
        return format!("{}", n.round() as i64);
    }
    let rounded = (n * 10000.0).round() / 10000.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded}")
    }
}

pub(super) fn value_label(d: &SettingDescriptor, v: &SettingValue) -> String {
    if let SettingValue::Text(value) = v {
        if let Some(summary) = super::tree_preferences::setting_summary(&d.key, value) {
            return summary;
        }
    }
    match v {
        SettingValue::Text(raw) if d.key == mochi_core::script_security::TRUSTED_TARGETS_KEY => {
            let count = mochi_core::script_security::parse_targets(raw).len();
            mochi_i18n::message(
                "settings.security.trustedTargets.summary",
                &[("count", count.to_string())],
            )
        }
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Number(n) => format_setting_number(d, *n),
        SettingValue::Text(s) if d.value_type == SettingValueType::Enum => enum_option_label(d, s),
        SettingValue::Text(s) if d.value_type == SettingValueType::Color => {
            let trimmed = s.trim();
            if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("auto")
                || trimmed.starts_with("var(")
            {
                mochi_i18n::text("settings.color.themeDefault").into()
            } else {
                s.clone()
            }
        }
        SettingValue::Text(s) if d.key == "ai.voice.api_key" => {
            if s.is_empty() {
                String::new()
            } else {
                "••••••••".into()
            }
        }
        SettingValue::Text(s) if is_font_family_setting(&d.key) => {
            crate::gfx::fonts::catalog()
                .display_for_setting(&d.key, s)
                .label
        }
        SettingValue::Text(s) => s.clone(),
    }
}

/// 正在编辑的输入框（数字/文本/颜色）。
pub struct EditingField {
    pub index: usize,
    pub field: TextField,
}

pub struct ContentModel<'a> {
    pub tab: &'a str,
    pub section: Option<&'a str>,
    pub query: &'a str,
    /// 读某个描述符的当前值。
    pub read: &'a dyn Fn(&SettingDescriptor) -> SettingValue,
    pub editing: Option<&'a EditingField>,
    pub pointer: Option<(f32, f32)>,
}

pub fn sync_editing_scroll(layout: &ContentLayout, editing: Option<&mut EditingField>) {
    let Some(edit) = editing else { return };
    let Some(rect) = layout.control_rect(edit.index) else {
        return;
    };
    let unit = app_settings::descriptors()
        .get(edit.index)
        .and_then(|d| d.unit.as_ref())
        .map(|u| {
            (text::measure(app_settings::unit(u).as_ref(), TextStyle::Caption) + 18.0).max(34.0)
        })
        .unwrap_or(0.0);
    edit.field
        .sync_singleline_scroll((rect.width() - unit - 20.0).max(1.0));
}
