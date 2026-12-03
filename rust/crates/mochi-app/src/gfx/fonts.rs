//! Windows DirectWrite 系统已安装字体枚举、校验与文本格式构建。
//!
//! 本模块只读取当前操作系统已安装的字体集合，不打包、不复制也不分发任何字体文件，
//! 避免字体版权风险，同时确保界面提供的每一项字体都可在当前机器真实渲染。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, OnceLock, RwLock};

use windows::core::{w, Interface, Result, HSTRING};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFont, IDWriteFont1, IDWriteFontCollection,
    IDWriteLocalizedStrings, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STYLE_OBLIQUE,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};

use crate::ui::draw::{Align, TextStyle};
use crate::ui::text::Emphasis;
use crate::ui::theme;

pub const UI_FONT_SETTING_KEY: &str = "appearance.uiFontFamily";
pub const DOCUMENT_FONT_SETTING_KEY: &str = "typography.fontFamily";
pub const CODE_FONT_SETTING_KEY: &str = "code.fontFamily";
pub const AI_CODE_FONT_SETTING_KEY: &str = "assistant.codeFontFamily";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontRole {
    Ui,
    Document,
    Code,
}

impl FontRole {
    pub fn from_setting_key(key: &str) -> Option<Self> {
        match key {
            UI_FONT_SETTING_KEY => Some(Self::Ui),
            DOCUMENT_FONT_SETTING_KEY => Some(Self::Document),
            CODE_FONT_SETTING_KEY | AI_CODE_FONT_SETTING_KEY => Some(Self::Code),
            _ => None,
        }
    }
}

pub fn is_font_family_setting(key: &str) -> bool {
    FontRole::from_setting_key(key).is_some()
}

/// 一套经 DirectWrite 校验真实已安装且可用于正常排版的系统字体族。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFont {
    /// 规范字体族名（优先 en-US，持久化稳定）。
    pub family: String,
    /// 中文区域本地化名称（如「微软雅黑」「宋体」），与 `family` 相同时为 `None`。
    pub zh_name: Option<String>,
    /// DirectWrite 暴露的全部区域名称，用于中英文互搜与旧配置匹配。
    pub aliases: Vec<String>,
    /// DirectWrite 报告的主字形是否为等宽字体。
    pub monospaced: bool,
    /// 是否包含常见简体中文字形。
    pub supports_cjk: bool,
    /// 是否包含基本拉丁字母与数字字形。
    pub supports_latin: bool,
}

impl SystemFont {
    /// 按当前应用界面语言返回展示名。
    pub fn display_name(&self) -> &str {
        if !mochi_i18n::is_english() {
            if let Some(zh) = self.zh_name.as_deref() {
                return zh;
            }
        }
        &self.family
    }

    /// 供搜索框匹配的检索词（中英文名、别名及衬线/无衬线/等宽/楷体/仿宋等分类词）。
    pub fn search_terms(&self) -> String {
        let mut terms = Vec::with_capacity(self.aliases.len() + 6);
        terms.push(self.family.clone());
        if let Some(zh) = &self.zh_name {
            terms.push(zh.clone());
        }
        for alias in &self.aliases {
            if !alias.eq_ignore_ascii_case(&self.family)
                && self.zh_name.as_deref() != Some(alias.as_str())
            {
                terms.push(alias.clone());
            }
        }
        if self.monospaced {
            terms.push("等宽 monospace mono code 代码".into());
        }
        if self.supports_cjk {
            terms.push("中文 cjk chinese 汉字".into());
        }
        let lower = self.family.to_ascii_lowercase();
        let zh_lower = self.zh_name.as_deref().unwrap_or("");
        if lower.contains("song")
            || lower.contains("serif")
            || lower.contains("georgia")
            || lower.contains("cambria")
            || lower.contains("times")
            || zh_lower.contains('宋')
        {
            terms.push("衬线 serif 宋体".into());
        }
        if lower.contains("yahei")
            || lower.contains("hei")
            || lower.contains("sans")
            || lower.contains("dengxian")
            || lower.contains("segoe")
            || lower.contains("inter")
            || zh_lower.contains('黑')
            || zh_lower.contains('等')
        {
            terms.push("无衬线 sans 黑体".into());
        }
        if lower.contains("kai") || zh_lower.contains('楷') {
            terms.push("楷体 kai 手写".into());
        }
        if lower.contains("fangsong") || zh_lower.contains("仿宋") {
            terms.push("仿宋 fangsong".into());
        }
        terms.join(" ")
    }

    /// 判断是否与配置或用户输入名称匹配（不区分大小写，支持规范名或任意区域别名）。
    pub fn matches_name(&self, name: &str) -> bool {
        let needle = name.trim();
        if needle.is_empty() {
            return false;
        }
        self.family.eq_ignore_ascii_case(needle)
            || self
                .zh_name
                .as_deref()
                .is_some_and(|zh| zh.eq_ignore_ascii_case(needle))
            || self
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(needle))
    }
}

/// 设置控件行内的字体展示摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontSettingDisplay {
    pub label: String,
    pub preview_family: String,
    pub missing: bool,
}

/// 当前机器已安装的系统字体目录。
#[derive(Debug, Clone, Default)]
pub struct SystemFontCatalog {
    fonts: Vec<SystemFont>,
}

const RECOMMENDED_UI: &[&str] = &[
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "DengXian",
    "Segoe UI Variable Text",
    "Segoe UI",
    "Noto Sans SC",
    "Noto Sans CJK SC",
    "Source Han Sans SC",
    "Source Han Sans CN",
    "HarmonyOS Sans SC",
    "MiSans",
    "Alibaba PuHuiTi",
    "Sarasa UI SC",
    "Sarasa Gothic SC",
    "Inter",
    "IBM Plex Sans",
    "SimHei",
    "SimSun",
];

const RECOMMENDED_DOCUMENT: &[&str] = &[
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "Noto Sans SC",
    "Noto Serif SC",
    "Source Han Sans SC",
    "Source Han Serif SC",
    "LXGW WenKai",
    "LXGW WenKai Screen",
    "DengXian",
    "SimSun",
    "NSimSun",
    "STSong",
    "STZhongsong",
    "KaiTi",
    "STKaiti",
    "FangSong",
    "STFangsong",
    "SimHei",
    "Georgia",
    "Cambria",
    "Segoe UI",
    "Inter",
    "Source Serif 4",
];

const RECOMMENDED_CODE: &[&str] = &[
    "Cascadia Mono",
    "Cascadia Code",
    "JetBrains Mono",
    "Fira Code",
    "Maple Mono",
    "Maple Mono NF CN",
    "Sarasa Mono SC",
    "Sarasa Term SC",
    "Consolas",
    "IBM Plex Mono",
    "Source Code Pro",
    "Hack",
    "Iosevka",
    "Ubuntu Sans Mono",
    "Ubuntu Mono",
    "DejaVu Sans Mono",
    "Roboto Mono",
    "Intel One Mono",
    "Courier New",
    "Lucida Console",
];

const FALLBACK_UI: &[&str] = &[
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "Segoe UI",
    "DengXian",
    "SimSun",
    "Arial",
];

const FALLBACK_CODE: &[&str] = &["Cascadia Mono", "Consolas", "Courier New", "Lucida Console"];

impl SystemFontCatalog {
    pub fn fonts(&self) -> &[SystemFont] {
        &self.fonts
    }

    pub fn find(&self, name: &str) -> Option<&SystemFont> {
        let needle = name.trim();
        if needle.is_empty() {
            return None;
        }
        self.fonts
            .iter()
            .find(|font| font.family.eq_ignore_ascii_case(needle))
            .or_else(|| self.fonts.iter().find(|font| font.matches_name(needle)))
    }

    pub fn is_installed(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// 该角色在当前系统上必定可用的默认字体。
    pub fn default_family(&self, role: FontRole) -> String {
        let chain = match role {
            FontRole::Ui | FontRole::Document => FALLBACK_UI,
            FontRole::Code => FALLBACK_CODE,
        };
        for candidate in chain {
            if let Some(font) = self.find(candidate) {
                return font.family.clone();
            }
        }
        if role == FontRole::Code {
            if let Some(mono) = self.fonts.iter().find(|font| font.monospaced) {
                return mono.family.clone();
            }
        }
        self.fonts
            .first()
            .map(|font| font.family.clone())
            .unwrap_or_else(|| match role {
                FontRole::Ui | FontRole::Document => theme::UI_FONT.to_owned(),
                FontRole::Code => "Consolas".to_owned(),
            })
    }

    /// 将配置中的字体名称解析为本机真实存在的规范 DirectWrite 字体族名。
    pub fn resolve_family(
        &self,
        requested: &str,
        role: FontRole,
        ui_resolved: Option<&str>,
    ) -> String {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            if role == FontRole::Document {
                if let Some(ui) = ui_resolved.filter(|value| !value.trim().is_empty()) {
                    return self
                        .find(ui)
                        .map(|font| font.family.clone())
                        .unwrap_or_else(|| ui.to_owned());
                }
            }
            return self.default_family(role);
        }
        if let Some(font) = self.find(trimmed) {
            return font.family.clone();
        }
        if role == FontRole::Document {
            if let Some(ui) = ui_resolved.filter(|value| !value.trim().is_empty()) {
                return ui.to_owned();
            }
        }
        self.default_family(role)
    }

    /// 针对角色筛选「本机确实已安装」的推荐字体列表。
    pub fn recommended_for(&self, role: FontRole) -> Vec<&SystemFont> {
        let list = match role {
            FontRole::Ui => RECOMMENDED_UI,
            FontRole::Document => RECOMMENDED_DOCUMENT,
            FontRole::Code => RECOMMENDED_CODE,
        };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for name in list {
            if let Some(font) = self.find(name) {
                if seen.insert(font.family.to_ascii_lowercase()) {
                    out.push(font);
                }
            }
        }
        out
    }

    /// 未进入推荐列表的其余等宽系统字体。
    pub fn other_monospaced(&self, excluded_lower: &HashSet<String>) -> Vec<&SystemFont> {
        let mut out: Vec<&SystemFont> = self
            .fonts
            .iter()
            .filter(|font| {
                font.monospaced && !excluded_lower.contains(&font.family.to_ascii_lowercase())
            })
            .collect();
        sort_fonts_for_locale(&mut out, false);
        out
    }

    /// 除已分组字体外的全部其余可用系统字体。
    pub fn remaining_fonts(
        &self,
        excluded_lower: &HashSet<String>,
        prefer_cjk: bool,
    ) -> Vec<&SystemFont> {
        let mut out: Vec<&SystemFont> = self
            .fonts
            .iter()
            .filter(|font| !excluded_lower.contains(&font.family.to_ascii_lowercase()))
            .collect();
        sort_fonts_for_locale(&mut out, prefer_cjk);
        out
    }

    /// 生成设置行控件的展示文案与真实字形预览字体族。
    pub fn display_for_setting(&self, key: &str, raw_value: &str) -> FontSettingDisplay {
        let role = FontRole::from_setting_key(key).unwrap_or(FontRole::Ui);
        let ui_raw = crate::ui::settings_values::text(UI_FONT_SETTING_KEY, theme::UI_FONT);
        let ui_resolved = self.resolve_family(&ui_raw, FontRole::Ui, None);
        let trimmed = raw_value.trim();

        if trimmed.is_empty() {
            if key == DOCUMENT_FONT_SETTING_KEY {
                let ui_display = self
                    .find(&ui_resolved)
                    .map(|font| font.display_name().to_owned())
                    .unwrap_or_else(|| ui_resolved.clone());
                return FontSettingDisplay {
                    label: mochi_i18n::message(
                        "settings.fonts.followInterfaceValue",
                        &[("font", ui_display)],
                    ),
                    preview_family: ui_resolved,
                    missing: false,
                };
            }
            let fallback = self.default_family(role);
            let display = self
                .find(&fallback)
                .map(|font| font.display_name().to_owned())
                .unwrap_or_else(|| fallback.clone());
            return FontSettingDisplay {
                label: display,
                preview_family: fallback,
                missing: false,
            };
        }

        if let Some(font) = self.find(trimmed) {
            return FontSettingDisplay {
                label: font.display_name().to_owned(),
                preview_family: font.family.clone(),
                missing: false,
            };
        }

        let fallback = self.resolve_family(trimmed, role, Some(&ui_resolved));
        FontSettingDisplay {
            label: mochi_i18n::message(
                "settings.fonts.notInstalled",
                &[("font", trimmed.to_owned())],
            ),
            preview_family: fallback,
            missing: true,
        }
    }
}

fn sort_fonts_for_locale(fonts: &mut [&SystemFont], prefer_cjk: bool) {
    fonts.sort_by(|a, b| {
        if prefer_cjk {
            b.supports_cjk.cmp(&a.supports_cjk)
        } else {
            std::cmp::Ordering::Equal
        }
        .then_with(|| {
            a.display_name()
                .to_lowercase()
                .cmp(&b.display_name().to_lowercase())
        })
        .then_with(|| {
            a.family
                .to_ascii_lowercase()
                .cmp(&b.family.to_ascii_lowercase())
        })
    });
}

fn cache_slot() -> &'static RwLock<Option<Arc<SystemFontCatalog>>> {
    static CACHE: OnceLock<RwLock<Option<Arc<SystemFontCatalog>>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

/// 读取进程缓存的系统已安装字体目录；首次调用时向 DirectWrite 查询一次。
pub fn catalog() -> Arc<SystemFontCatalog> {
    if let Ok(guard) = cache_slot().read() {
        if let Some(cached) = guard.as_ref() {
            return cached.clone();
        }
    }
    load_catalog(false)
}

/// 强制向 Windows DirectWrite 重新检查系统字体变化（用户打开字体选择器时调用）。
pub fn refresh_catalog() -> Arc<SystemFontCatalog> {
    load_catalog(true)
}

fn load_catalog(check_for_updates: bool) -> Arc<SystemFontCatalog> {
    let built = Arc::new(enumerate_with_shared_factory(check_for_updates));
    if let Ok(mut guard) = cache_slot().write() {
        *guard = Some(built.clone());
    }
    built
}

fn enumerate_with_shared_factory(check_for_updates: bool) -> SystemFontCatalog {
    // SAFETY: 创建进程级共享 `IDWriteFactory`，仅用于只读枚举系统字体集合。
    let Ok(dwrite) = (unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) })
    else {
        return SystemFontCatalog::default();
    };
    enumerate_from_factory(&dwrite, check_for_updates)
}

fn enumerate_from_factory(dwrite: &IDWriteFactory, check_for_updates: bool) -> SystemFontCatalog {
    let mut collection: Option<IDWriteFontCollection> = None;
    // SAFETY: `collection` 为栈上输出槽，`dwrite` 为有效 DirectWrite 工厂。
    if unsafe { dwrite.GetSystemFontCollection(&mut collection, check_for_updates) }.is_err() {
        return SystemFontCatalog::default();
    }
    let Some(collection) = collection else {
        return SystemFontCatalog::default();
    };
    // SAFETY: `collection` 为刚获取的有效系统字体集合。
    let count = unsafe { collection.GetFontFamilyCount() };
    let mut seen = HashSet::new();
    let mut fonts = Vec::with_capacity(count as usize);

    for index in 0..count {
        // SAFETY: `index < count`，按索引读取只读字体族对象。
        let Ok(family_obj) = (unsafe { collection.GetFontFamily(index) }) else {
            continue;
        };
        // SAFETY: 读取该字体族的常规字重主字形，用于校验符号字体与字形覆盖。
        let Ok(font) = (unsafe {
            family_obj.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )
        }) else {
            continue;
        };
        // SAFETY: 只读查询符号字体标记，过滤图标/装饰符号字体。
        if unsafe { font.IsSymbolFont().as_bool() } {
            continue;
        }
        let supports_latin = has_all_chars(&font, &['A', 'a', '0']);
        let supports_cjk = has_all_chars(&font, &['中', '文', '一']);
        if !supports_latin && !supports_cjk {
            continue;
        }
        // SAFETY: 读取多语言字体族名表。
        let Ok(names) = (unsafe { family_obj.GetFamilyNames() }) else {
            continue;
        };
        let Some((canonical, zh_name, aliases)) = extract_localized_names(&names) else {
            continue;
        };
        if is_internal_or_virtual_family(&canonical) {
            continue;
        }
        if !seen.insert(canonical.to_ascii_lowercase()) {
            continue;
        }
        let monospaced = font
            .cast::<IDWriteFont1>()
            .ok()
            .map(|font1| {
                // SAFETY: `font1` 已通过 COM `QueryInterface` 确认实现 `IDWriteFont1`。
                unsafe { font1.IsMonospacedFont().as_bool() }
            })
            .unwrap_or(false);

        fonts.push(SystemFont {
            family: canonical,
            zh_name,
            aliases,
            monospaced,
            supports_cjk,
            supports_latin,
        });
    }

    fonts.sort_by(|a, b| {
        a.family
            .to_ascii_lowercase()
            .cmp(&b.family.to_ascii_lowercase())
    });
    SystemFontCatalog { fonts }
}

fn is_internal_or_virtual_family(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed.starts_with('@')
        || trimmed.eq_ignore_ascii_case("Global Sans Serif")
        || trimmed.eq_ignore_ascii_case("Global Serif")
        || trimmed.eq_ignore_ascii_case("Global Monospace")
        || trimmed.eq_ignore_ascii_case("Global User Interface")
}

fn has_all_chars(font: &IDWriteFont, chars: &[char]) -> bool {
    chars.iter().all(|&ch| {
        // SAFETY: `HasCharacter` 为无副作用只读字形检查。
        unsafe { font.HasCharacter(ch as u32) }
            .map(|exists| exists.as_bool())
            .unwrap_or(false)
    })
}

fn read_localized_string(names: &IDWriteLocalizedStrings, index: u32) -> Option<String> {
    // SAFETY: `index` 由调用方保证小于 `GetCount()`，缓冲区长度含 NUL 终止符。
    let len = unsafe { names.GetStringLength(index) }.ok()? as usize;
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len + 1];
    // SAFETY: `buf` 长度为 `len + 1`，满足 DirectWrite `GetString` 写入与 NUL 终止要求。
    unsafe { names.GetString(index, &mut buf) }.ok()?;
    let value = String::from_utf16_lossy(&buf[..len]).trim().to_owned();
    (!value.is_empty()).then_some(value)
}

fn find_locale_string(names: &IDWriteLocalizedStrings, locale: &HSTRING) -> Option<String> {
    let mut index = 0u32;
    let mut exists = windows::core::BOOL(0);
    // SAFETY: `locale` 以 NUL 结尾，`index` 与 `exists` 为栈上有效输出槽。
    unsafe { names.FindLocaleName(locale, &mut index, &mut exists) }.ok()?;
    if !exists.as_bool() {
        return None;
    }
    read_localized_string(names, index)
}

fn extract_localized_names(
    names: &IDWriteLocalizedStrings,
) -> Option<(String, Option<String>, Vec<String>)> {
    // SAFETY: 只读查询本地化名称条数。
    let count = unsafe { names.GetCount() };
    if count == 0 {
        return None;
    }
    let canonical = find_locale_string(names, &HSTRING::from("en-US"))
        .or_else(|| find_locale_string(names, &HSTRING::from("en")))
        .or_else(|| read_localized_string(names, 0))?;
    let zh_raw = find_locale_string(names, &HSTRING::from("zh-CN"))
        .or_else(|| find_locale_string(names, &HSTRING::from("zh-Hans")))
        .or_else(|| find_locale_string(names, &HSTRING::from("zh-SG")))
        .or_else(|| find_locale_string(names, &HSTRING::from("zh-TW")))
        .or_else(|| find_locale_string(names, &HSTRING::from("zh-Hant")));
    let zh_name = zh_raw.filter(|zh| !zh.eq_ignore_ascii_case(&canonical));

    let mut aliases = Vec::new();
    let mut seen = HashSet::new();
    for i in 0..count {
        if let Some(value) = read_localized_string(names, i) {
            if seen.insert(value.to_ascii_lowercase()) {
                aliases.push(value);
            }
        }
    }
    Some((canonical, zh_name, aliases))
}

pub fn active_ui_font_family() -> String {
    let catalog = catalog();
    let raw = crate::ui::settings_values::text(UI_FONT_SETTING_KEY, theme::UI_FONT);
    catalog.resolve_family(&raw, FontRole::Ui, None)
}

pub fn active_document_font_family() -> String {
    let catalog = catalog();
    let ui_raw = crate::ui::settings_values::text(UI_FONT_SETTING_KEY, theme::UI_FONT);
    let ui = catalog.resolve_family(&ui_raw, FontRole::Ui, None);
    let doc_raw = crate::ui::settings_values::text(DOCUMENT_FONT_SETTING_KEY, theme::UI_FONT);
    catalog.resolve_family(&doc_raw, FontRole::Document, Some(&ui))
}

pub fn active_code_font_family() -> String {
    let catalog = catalog();
    let raw = crate::ui::settings_values::text(CODE_FONT_SETTING_KEY, "Cascadia Mono");
    catalog.resolve_family(&raw, FontRole::Code, None)
}

pub fn active_ai_code_font_family() -> String {
    let catalog = catalog();
    let raw = crate::ui::settings_values::text(AI_CODE_FONT_SETTING_KEY, "Consolas");
    catalog.resolve_family(&raw, FontRole::Code, None)
}

/// 供单行预览绘制使用的 DirectWrite 文本格式。
pub(super) fn create_preview_format(
    dwrite: &IDWriteFactory,
    family: &str,
    size: f32,
    align: Align,
) -> Result<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat> {
    let resolved = catalog().resolve_family(family, FontRole::Ui, None);
    let family_h = HSTRING::from(resolved.as_str());
    let clamped_size = preview_size(size);
    // SAFETY: `family_h` 与 `w!("zh-CN")` 均以 NUL 结尾，`clamped_size` 为正数。
    let format = unsafe {
        dwrite.CreateTextFormat(
            &family_h,
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            clamped_size,
            w!("zh-CN"),
        )?
    };
    // SAFETY: 新建的 `IDWriteTextFormat` 尚未共享，就地配置对齐与不折行。
    unsafe {
        format.SetTextAlignment(match align {
            Align::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
        })?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
    }
    Ok(format)
}

/// Shared by drawing, measurement, canvas and PDF export. Construction creates no
/// DirectWrite formats and does not enumerate fonts; each combination is built on use.
pub(super) struct Formats {
    factory: IDWriteFactory,
    standard: RefCell<HashMap<(TextStyle, Align, Emphasis), IDWriteTextFormat>>,
    previews: RefCell<super::text_cache::Lru<(String, u32, Align), IDWriteTextFormat>>,
}

impl Formats {
    pub(super) fn new(factory: IDWriteFactory) -> Rc<Self> {
        Rc::new(Self {
            factory,
            standard: RefCell::new(HashMap::new()),
            previews: RefCell::new(super::text_cache::Lru::new(128, 256 * 1024)),
        })
    }

    pub(super) fn clear(&self) {
        self.standard.borrow_mut().clear();
        self.previews.borrow_mut().clear();
    }

    pub(super) fn get(&self, key: &(TextStyle, Align, Emphasis)) -> Option<IDWriteTextFormat> {
        let key = (key.0, key.1, key.2.font_emphasis());
        if let Some(format) = self.standard.borrow().get(&key) {
            return Some(format.clone());
        }
        let format = create_format(&self.factory, key.0, key.1, key.2).ok()?;
        self.standard.borrow_mut().insert(key, format.clone());
        Some(format)
    }

    pub(super) fn preview(
        &self,
        family: &str,
        size: f32,
        align: Align,
    ) -> Option<IDWriteTextFormat> {
        let size = preview_size(size);
        let bits = size.to_bits();
        let hash = super::text_cache::fingerprint((family, bits, align));
        if let Some(format) = self.previews.borrow_mut().get(hash, |key| {
            key.0 == family && key.1 == bits && key.2 == align
        }) {
            return Some(format.clone());
        }
        let format = create_preview_format(&self.factory, family, size, align).ok()?;
        self.previews.borrow_mut().insert(
            hash,
            (family.to_owned(), bits, align),
            format.clone(),
            family.len() + 1024,
        );
        Some(format)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.standard.borrow().len() + self.previews.borrow().len()
    }
}

pub(super) fn preview_size(size: f32) -> f32 {
    if size.is_finite() {
        size.clamp(8.0, 96.0)
    } else {
        14.0
    }
}

fn create_format(
    dwrite: &IDWriteFactory,
    style: TextStyle,
    align: Align,
    emphasis: Emphasis,
) -> Result<IDWriteTextFormat> {
    let base_weight = match style {
        TextStyle::Ai { kind: 1..=4, .. } => DWRITE_FONT_WEIGHT(650),
        TextStyle::DocumentTitle => DWRITE_FONT_WEIGHT_BOLD,
        TextStyle::Title | TextStyle::Large | TextStyle::Display | TextStyle::Metric => {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        }
        TextStyle::Heading1 => {
            DWRITE_FONT_WEIGHT(crate::ui::editor_preferences::current().heading_weight[0])
        }
        TextStyle::Heading2 => {
            DWRITE_FONT_WEIGHT(crate::ui::editor_preferences::current().heading_weight[1])
        }
        TextStyle::Heading3 => {
            DWRITE_FONT_WEIGHT(crate::ui::editor_preferences::current().heading_weight[2])
        }
        TextStyle::Heading4 => {
            DWRITE_FONT_WEIGHT(crate::ui::editor_preferences::current().heading_weight[3])
        }
        TextStyle::Heading5 => {
            DWRITE_FONT_WEIGHT(crate::ui::editor_preferences::current().heading_weight[4])
        }
        TextStyle::Heading6 => {
            DWRITE_FONT_WEIGHT(crate::ui::editor_preferences::current().heading_weight[5])
        }
        _ => DWRITE_FONT_WEIGHT_NORMAL,
    };
    let size = style.font_size();
    let family = if matches!(style, TextStyle::Ai { kind: 5, .. }) {
        active_ai_code_font_family()
    } else if matches!(
        style,
        TextStyle::Mono | TextStyle::DocumentMono | TextStyle::Clock
    ) {
        active_code_font_family()
    } else if matches!(
        style,
        TextStyle::Document
            | TextStyle::DocumentTitle
            | TextStyle::Heading1
            | TextStyle::Heading2
            | TextStyle::Heading3
            | TextStyle::Heading4
            | TextStyle::Heading5
            | TextStyle::Heading6
            | TextStyle::Table
    ) {
        active_document_font_family()
    } else {
        active_ui_font_family()
    };
    let weight = if matches!(emphasis, Emphasis::Bold | Emphasis::BoldItalic)
        || matches!(emphasis, Emphasis::Styled { flags, .. } if flags & 1 != 0)
    {
        DWRITE_FONT_WEIGHT_BOLD
    } else {
        base_weight
    };
    let slant = if matches!(emphasis, Emphasis::Italic | Emphasis::BoldItalic)
        || matches!(emphasis, Emphasis::Styled { flags, .. } if flags & 2 != 0)
    {
        DWRITE_FONT_STYLE_OBLIQUE
    } else {
        DWRITE_FONT_STYLE_NORMAL
    };
    let (family, size) = if emphasis == Emphasis::Math {
        (
            "Cambria Math".to_owned(),
            size * crate::ui::text::math_scale(style),
        )
    } else if emphasis.base() == Emphasis::Code {
        if matches!(style, TextStyle::Ai { .. }) {
            (active_ai_code_font_family(), size * 0.9)
        } else {
            (active_code_font_family(), size)
        }
    } else {
        (family, size)
    };
    let family = HSTRING::from(family);
    // SAFETY: `family` 与 `w!("zh-CN")` 均以 NUL 结尾，`size` 为正数。
    let f = unsafe {
        dwrite.CreateTextFormat(
            &family,
            None,
            weight,
            slant,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("zh-CN"),
        )?
    };
    // SAFETY: 新创建的 `IDWriteTextFormat` 尚未共享，就地配置对齐与不折行。
    unsafe {
        f.SetTextAlignment(match align {
            Align::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
        })?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directwrite_catalog_enumerates_usable_non_symbol_system_fonts() {
        let cat = refresh_catalog();
        assert!(
            cat.fonts().len() >= 5,
            "Windows should expose multiple usable system fonts"
        );
        for font in cat.fonts() {
            assert!(!font.family.trim().is_empty());
            assert!(!font.family.starts_with('@'));
            assert!(font.supports_latin || font.supports_cjk);
        }
        for symbol_font in [
            "Webdings",
            "Wingdings",
            "Wingdings 2",
            "Wingdings 3",
            "Symbol",
            "Segoe MDL2 Assets",
            "Segoe Fluent Icons",
            "Marlett",
        ] {
            assert!(
                !cat.is_installed(symbol_font),
                "symbol/icon font {symbol_font} must be excluded from text font picker"
            );
        }
    }

    #[test]
    fn recommended_fonts_are_strictly_installed_on_this_machine() {
        let cat = catalog();
        for role in [FontRole::Ui, FontRole::Document, FontRole::Code] {
            let recommended = cat.recommended_for(role);
            assert!(
                !recommended.is_empty(),
                "role {role:?} should have at least one installed recommended font"
            );
            for font in recommended {
                assert!(
                    cat.is_installed(&font.family),
                    "recommended font {} must be genuinely installed",
                    font.family
                );
            }
        }
    }

    #[test]
    fn resolver_handles_localized_aliases_inheritance_and_missing_fonts() {
        let cat = catalog();
        let fallback_ui = cat.resolve_family("DefinitelyMissingFont99999", FontRole::Ui, None);
        assert!(cat.is_installed(&fallback_ui));

        let fallback_code = cat.resolve_family("DefinitelyMissingMono99999", FontRole::Code, None);
        assert!(cat.is_installed(&fallback_code));

        // 文档字体留空时跟随界面字体
        let inherited = cat.resolve_family("", FontRole::Document, Some(&fallback_code));
        assert_eq!(inherited, fallback_code);

        // 若本机安装了宋体，中文别名应解析到规范家族名 SimSun
        if let Some(simsun) = cat.find("SimSun") {
            assert_eq!(
                cat.resolve_family("宋体", FontRole::Document, None),
                simsun.family
            );
        }
    }

    #[test]
    fn display_for_setting_marks_missing_fonts_and_follow_interface() {
        let cat = catalog();
        let missing = cat.display_for_setting(DOCUMENT_FONT_SETTING_KEY, "NotInstalledFontXYZ");
        assert!(missing.missing);
        assert!(cat.is_installed(&missing.preview_family));

        let follow = cat.display_for_setting(DOCUMENT_FONT_SETTING_KEY, "");
        assert!(!follow.missing);
        assert!(cat.is_installed(&follow.preview_family));
    }
}
