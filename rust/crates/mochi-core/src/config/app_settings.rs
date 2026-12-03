//! 原生设置描述表；保留与原 TS 注册表同名设置键的持久化兼容。
//! 数字钳制不吸附 step；枚举忽略大小写读取、按规范拼写写回。解析失败取默认值。

use std::sync::{Arc, LazyLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::settings::SettingsService;

const RAW: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/setting-descriptors.json"
));

/// 设置值的三种形态。序列化成裸 JSON 标量，与 TS 的 `SettingValue` 同形。
#[derive(Debug, Clone, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Number(f64),
    Text(String),
}

impl SettingValue {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Bool(b) => json!(b),
            // 整数值按整型输出为 1000，避免序列化为 1000.0
            Self::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => json!(*n as i64),
            Self::Number(n) => json!(n),
            Self::Text(s) => json!(s),
        }
    }

    /// 落盘用的字符串形式。
    pub fn to_storage(&self) -> String {
        match self {
            Self::Bool(b) => b.to_string(),
            Self::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => (*n as i64).to_string(),
            Self::Number(n) => n.to_string(),
            Self::Text(s) => s.clone(),
        }
    }
}

impl Serialize for SettingValue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(s)
    }
}

impl<'de> Deserialize<'de> for SettingValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match Value::deserialize(d)? {
            Value::Bool(b) => Ok(Self::Bool(b)),
            Value::Number(n) => n.as_f64().map(Self::Number).ok_or_else(|| {
                D::Error::custom(mochi_i18n::text("settings.errors.value.nonFinite"))
            }),
            Value::String(s) => Ok(Self::Text(s)),
            other => Err(D::Error::custom(mochi_i18n::message(
                "settings.errors.value.unsupported",
                &[("value", other.to_string())],
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingValueType {
    Boolean,
    Number,
    Enum,
    String,
    Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SettingCategory {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingDescriptor {
    pub key: String,
    pub category: String,
    pub label: String,
    pub value_type: SettingValueType,
    pub default_value: SettingValue,
    pub ui_tab: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub options: Option<Vec<String>>,
    /// Localized labels keyed by the stable stored enum value. The option values themselves
    /// remain the persistence and tool-contract values.
    #[serde(default)]
    pub option_labels: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub ui_section: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Registry {
    categories: Vec<SettingCategory>,
    descriptors: Vec<SettingDescriptor>,
}

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    serde_json::from_str(RAW).expect("设置注册表 JSON 损坏——请检查 assets/setting-descriptors.json")
});

pub fn categories() -> &'static [SettingCategory] {
    &REGISTRY.categories
}

pub fn descriptors() -> &'static [SettingDescriptor] {
    &REGISTRY.descriptors
}

pub fn descriptor(key: &str) -> Option<&'static SettingDescriptor> {
    REGISTRY.descriptors.iter().find(|d| d.key == key)
}

pub fn category_label(id: &str) -> Option<&'static str> {
    REGISTRY
        .categories
        .iter()
        .find(|c| c.id == id)
        .map(|c| mochi_i18n::text(&c.label))
}

/// Resolve a descriptor label using the active locale. Descriptors retain stable message keys,
/// so changing the application language does not require rebuilding the registry.
pub fn label(descriptor: &SettingDescriptor) -> &'static str {
    mochi_i18n::text(&descriptor.label)
}

/// Resolve the descriptor's display unit without changing its registry value.
/// Symbolic units stay unchanged; natural-language units are localized for UI and snapshots.
pub fn unit(value: &str) -> std::borrow::Cow<'_, str> {
    if value.starts_with("settings.units.") {
        std::borrow::Cow::Borrowed(mochi_i18n::text(value))
    } else {
        std::borrow::Cow::Borrowed(value)
    }
}

/// Resolve an optional descriptor description using the active locale.
pub fn description(descriptor: &SettingDescriptor) -> Option<&'static str> {
    descriptor.description.as_deref().map(mochi_i18n::text)
}

/// Resolve an enum label without changing the stored option value.
pub fn option_label<'a>(descriptor: &SettingDescriptor, value: &'a str) -> &'a str {
    descriptor
        .option_labels
        .as_ref()
        .and_then(|labels| labels.get(value))
        .map(|key| mochi_i18n::text(key))
        .unwrap_or(value)
}

pub fn is_category(id: &str) -> bool {
    category_label(id).is_some()
}

pub fn category_ids() -> Vec<&'static str> {
    REGISTRY.categories.iter().map(|c| c.id.as_str()).collect()
}

/// 关键词检索。匹配 key、当前语言的标签、说明、分类名与枚举标签，大小写不敏感。
/// 空查询返回全部（对齐 TS 的 `searchSettings`）。
pub fn search(query: &str) -> Vec<&'static SettingDescriptor> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return REGISTRY.descriptors.iter().collect();
    }
    REGISTRY
        .descriptors
        .iter()
        .filter(|d| {
            let mut hay = format!(
                "{} {} {} {}",
                d.key,
                label(d),
                description(d).unwrap_or(""),
                category_label(&d.category).unwrap_or("")
            );
            if let Some(options) = &d.options {
                hay.push(' ');
                hay.push_str(&options.join(" "));
                hay.push(' ');
                hay.push_str(
                    &options
                        .iter()
                        .map(|option| option_label(d, option))
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
            hay.to_lowercase().contains(&needle)
        })
        .collect()
}

#[derive(Debug)]
pub struct Coerced {
    pub value: SettingValue,
    /// 数值被钳制到合法范围时为 true，需如实返回给模型以反映实际生效值。
    pub clamped: bool,
}

/// 把模型给的任意 JSON 值收敛成该设置项的合法值。对齐 TS 的 `coerceSettingValue`。
pub fn coerce(descriptor: &SettingDescriptor, raw: &Value) -> Result<Coerced, String> {
    let key = &descriptor.key;
    match descriptor.value_type {
        SettingValueType::Boolean => {
            let b = match raw {
                Value::Bool(b) => Some(*b),
                Value::String(s) if s == "true" || s == "1" => Some(true),
                Value::String(s) if s == "false" || s == "0" => Some(false),
                Value::Number(n) if n.as_f64() == Some(1.0) => Some(true),
                Value::Number(n) if n.as_f64() == Some(0.0) => Some(false),
                _ => None,
            }
            .ok_or_else(|| {
                mochi_i18n::message(
                    "settings.errors.coerce.boolean",
                    &[
                        ("label", label(descriptor).to_owned()),
                        ("key", key.clone()),
                        ("value", raw.to_string()),
                    ],
                )
            })?;
            Ok(Coerced {
                value: SettingValue::Bool(b),
                clamped: false,
            })
        }

        SettingValueType::Number => {
            let parsed = match raw {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.trim().parse::<f64>().ok(),
                Value::Bool(_) | Value::Null | Value::Array(_) | Value::Object(_) => None,
            }
            .filter(|n| n.is_finite())
            .ok_or_else(|| {
                mochi_i18n::message(
                    "settings.errors.coerce.number",
                    &[
                        ("label", label(descriptor).to_owned()),
                        ("key", key.clone()),
                        ("value", raw.to_string()),
                    ],
                )
            })?;

            let bounded = parsed
                .min(descriptor.max.unwrap_or(f64::INFINITY))
                .max(descriptor.min.unwrap_or(f64::NEG_INFINITY));
            Ok(Coerced {
                value: SettingValue::Number(bounded),
                clamped: bounded != parsed,
            })
        }

        SettingValueType::Enum => {
            let text = raw
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| scalar_to_string(raw));
            let text = text.trim();
            let empty: Vec<String> = Vec::new();
            let options = descriptor.options.as_ref().unwrap_or(&empty);
            let matched = options
                .iter()
                .find(|o| o.eq_ignore_ascii_case(text))
                .ok_or_else(|| {
                    let labels = options
                        .iter()
                        .map(|option| {
                            let label = option_label(descriptor, option);
                            if label == option {
                                option.clone()
                            } else {
                                format!("{option} ({label})")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" / ");
                    mochi_i18n::message(
                        "settings.errors.coerce.enum",
                        &[
                            ("label", label(descriptor).to_owned()),
                            ("key", key.clone()),
                            ("options", labels),
                            ("value", raw.to_string()),
                        ],
                    )
                })?;
            Ok(Coerced {
                value: SettingValue::Text(matched.clone()),
                clamped: false,
            })
        }

        SettingValueType::String | SettingValueType::Color => {
            if raw.is_null() {
                return Err(mochi_i18n::message(
                    "settings.errors.coerce.string",
                    &[
                        ("label", label(descriptor).to_owned()),
                        ("key", key.clone()),
                    ],
                ));
            }
            if key == "appearance.accentColor" {
                return normalize_accent(raw.as_str().unwrap_or_default())
                    .map(|value| Coerced {
                        value: SettingValue::Text(value),
                        clamped: false,
                    })
                    .ok_or_else(|| mochi_i18n::text("settings.errors.color.accent").to_owned());
            }
            if descriptor.value_type == SettingValueType::Color {
                let value = raw
                    .as_str()
                    .and_then(|text| normalize_color(descriptor, text))
                    .ok_or_else(|| {
                        mochi_i18n::message(
                            "settings.errors.color.value",
                            &[
                                ("label", label(descriptor).to_owned()),
                                ("key", key.clone()),
                            ],
                        )
                    })?;
                return Ok(Coerced {
                    value: SettingValue::Text(value),
                    clamped: false,
                });
            }
            Ok(Coerced {
                value: SettingValue::Text(scalar_to_string(raw)),
                clamped: false,
            })
        }
    }
}

/// 对齐 JS 的 `String(raw)`：字符串取原文，其余走 JSON 表示。
fn scalar_to_string(raw: &Value) -> String {
    match raw {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// 注册表的读写门面：按 key 存进应用设置文件，缺失或损坏时退回默认值。
pub struct AppSettings {
    store: Arc<SettingsService>,
}

impl AppSettings {
    pub fn new(store: Arc<SettingsService>) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &Arc<SettingsService> {
        &self.store
    }

    /// 当前值。未设置过、或磁盘上的值与声明类型对不上，都退回默认值。
    pub fn read(&self, descriptor: &SettingDescriptor) -> SettingValue {
        let Some(raw) = self.store.get(&storage_key(&descriptor.key)) else {
            // 旧版把新建格式和简洁工具栏绑定在同一个开关上。显式选择过
            // 完整模式的用户继续新建 .mc；新格式选项一旦保存就独立生效。
            if descriptor.key == "editor.defaultDocumentFormat"
                && self.store.get("app.editor.simpleDocumentMode").as_deref() == Some("false")
            {
                return SettingValue::Text("mc".into());
            }
            return descriptor.default_value.clone();
        };
        parse_stored(descriptor, &raw).unwrap_or_else(|| descriptor.default_value.clone())
    }

    /// 普通新笔记的扩展名；模板、导入和已有文件保留各自明确的格式。
    pub fn default_document_extension(&self) -> &'static str {
        if descriptor("editor.defaultDocumentFormat")
            .is_some_and(|item| self.read(item) == SettingValue::Text("mc".into()))
        {
            ".mc"
        } else {
            ".md"
        }
    }

    /// The saved interface language, normalized to a supported locale.
    pub fn language(&self) -> String {
        let saved = descriptor(mochi_i18n::SETTING_KEY)
            .map(|item| self.read(item).to_storage())
            .unwrap_or_else(|| mochi_i18n::DEFAULT_LOCALE.to_owned());
        mochi_i18n::normalize_locale(&saved).to_owned()
    }

    pub fn write(&self, descriptor: &SettingDescriptor, value: &SettingValue) {
        // 从旧版配置读到的格式先独立保存，再调整工具栏；新界面中的两个
        // 控件互不改变，旧版已经保存的格式选择仍然保留。
        if descriptor.key == "editor.simpleDocumentMode"
            && self.store.get("app.editor.defaultDocumentFormat").is_none()
        {
            self.store.set(
                "app.editor.defaultDocumentFormat",
                self.default_document_extension().trim_start_matches('.'),
            );
        }
        self.store
            .set(&storage_key(&descriptor.key), &value.to_storage());
    }

    /// 恢复默认时删除对应键（不写入静态默认值），使未修改的设置能随上游默认值更新。
    pub fn reset(&self, descriptor: &SettingDescriptor) {
        if descriptor.key == "editor.simpleDocumentMode"
            && self.store.get("app.editor.defaultDocumentFormat").is_none()
        {
            self.store.set(
                "app.editor.defaultDocumentFormat",
                self.default_document_extension().trim_start_matches('.'),
            );
        }
        // 删除新键会重新启用旧开关的兼容值。恢复格式默认值时显式保存
        // .md，保留用户已有的工具栏偏好。
        if descriptor.key == "editor.defaultDocumentFormat"
            && self.store.get("app.editor.simpleDocumentMode").is_some()
        {
            self.write(descriptor, &descriptor.default_value);
            return;
        }
        self.store.remove(&storage_key(&descriptor.key));
    }

    pub fn flush(&self) -> anyhow::Result<()> {
        self.store.flush()
    }

    /// 给模型看的快照，字段与 TS 的 `SettingSnapshot` 同名同形。
    pub fn snapshot(&self, descriptor: &SettingDescriptor) -> Value {
        let value = self.read(descriptor);
        let mut out = json!({
            "key": descriptor.key,
            "category": descriptor.category,
            "categoryLabel": category_label(&descriptor.category).unwrap_or_default(),
            "label": label(descriptor),
            "type": descriptor.value_type,
            "value": value,
            "defaultValue": descriptor.default_value,
            "isDefault": value == descriptor.default_value,
            "uiTab": descriptor.ui_tab,
        });
        let obj = out.as_object_mut().expect("刚构造的就是对象");
        // 可选字段缺失时整个键都不出现，与 TS 的 undefined 语义一致，
        // 免得模型看到一堆 null 以为"这项没有范围限制"。
        if descriptor.description.is_some() {
            obj.insert(
                "description".into(),
                json!(description(descriptor).unwrap_or("")),
            );
        }
        if let Some(v) = descriptor.min {
            obj.insert("min".into(), json!(v));
        }
        if let Some(v) = descriptor.max {
            obj.insert("max".into(), json!(v));
        }
        if let Some(v) = descriptor.step {
            obj.insert("step".into(), json!(v));
        }
        if let Some(v) = &descriptor.unit {
            obj.insert("unit".into(), json!(unit(v).as_ref()));
        }
        if let Some(v) = &descriptor.options {
            obj.insert("options".into(), json!(v));
            obj.insert(
                "optionLabels".into(),
                json!(v
                    .iter()
                    .map(|value| (value.clone(), option_label(descriptor, value)))
                    .collect::<std::collections::BTreeMap<_, _>>()),
            );
        }
        out
    }
}

/// 为设置键添加前缀，避免与已有的 AI 服务方配置键重名。
fn storage_key(key: &str) -> String {
    format!("app.{key}")
}

fn parse_stored(descriptor: &SettingDescriptor, raw: &str) -> Option<SettingValue> {
    if descriptor.key == "appearance.accentColor" {
        return normalize_accent(raw).map(SettingValue::Text);
    }
    match descriptor.value_type {
        SettingValueType::Boolean => match raw {
            "true" => Some(SettingValue::Bool(true)),
            "false" => Some(SettingValue::Bool(false)),
            _ => None,
        },
        SettingValueType::Number => raw
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|n| {
                n.max(descriptor.min.unwrap_or(f64::NEG_INFINITY))
                    .min(descriptor.max.unwrap_or(f64::INFINITY))
            })
            .map(SettingValue::Number),
        SettingValueType::Enum => descriptor
            .options
            .as_ref()?
            .iter()
            .find(|o| o.as_str() == raw)
            .map(|o| SettingValue::Text(o.clone())),
        SettingValueType::String => Some(SettingValue::Text(raw.into())),
        SettingValueType::Color => normalize_color(descriptor, raw).map(SettingValue::Text),
    }
}

fn normalize_color(descriptor: &SettingDescriptor, raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.eq_ignore_ascii_case("auto") || text.is_empty() {
        return Some("auto".into());
    }
    // 兼容既有的主题变量默认值；任意 CSS 表达式并不受原生绘制器支持。
    if matches!(&descriptor.default_value, SettingValue::Text(default) if default == text && text.starts_with("var(--"))
    {
        return Some(text.into());
    }
    if let Some(color) = normalize_accent(text) {
        return Some(color);
    }
    // 旧版允许带 alpha 的 CSS 色值，但原生绘制只使用 RGB；读取时保留原来的颜色。
    if let Some(hex) = text.strip_prefix('#') {
        if hex.len() == 8 && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!("#{}", hex[..6].to_ascii_lowercase()));
        }
    }
    let (body, has_alpha) = if let Some(body) = text.strip_prefix("rgba(") {
        (body, true)
    } else {
        (text.strip_prefix("rgb(")?, false)
    };
    let parts = body.strip_suffix(')')?.split(',').collect::<Vec<_>>();
    if parts.len() != if has_alpha { 4 } else { 3 } {
        return None;
    }
    if has_alpha {
        let alpha = parts[3].trim().parse::<f32>().ok()?;
        if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
            return None;
        }
    }
    let channels = parts[..3]
        .iter()
        .map(|value| value.trim().parse::<u8>().ok())
        .collect::<Option<Vec<_>>>()?;
    Some(format!(
        "#{:02x}{:02x}{:02x}",
        channels[0], channels[1], channels[2]
    ))
}

fn normalize_accent(raw: &str) -> Option<String> {
    let hex = raw.trim().strip_prefix('#')?;
    if !matches!(hex.len(), 3 | 6) || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let hex = if hex.len() == 3 {
        hex.chars().flat_map(|c| [c, c]).collect::<String>()
    } else {
        hex.to_owned()
    };
    Some(format!("#{}", hex.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_i18n::with_locale;

    #[test]
    fn native_sidebar_sort_modes_match_the_drag_menu_and_roundtrip() {
        let (_settings_directory, settings) = app_settings();
        let descriptor = d("sidebar.sortOrder");
        assert_eq!(
            descriptor.default_value,
            SettingValue::Text("manual".into())
        );
        for mode in ["manual", "name", "name-desc"] {
            let value = coerce(descriptor, &json!(mode)).unwrap().value;
            settings.write(descriptor, &value);
            assert_eq!(settings.read(descriptor), value);
        }
    }

    fn app_settings() -> (crate::test_support::TempWorkspace, AppSettings) {
        let workspace = crate::test_support::TempWorkspace::new("app-settings-");
        let settings = AppSettings::new(Arc::new(SettingsService::new(Some(
            workspace.join("settings.json"),
        ))));
        (workspace, settings)
    }

    fn d(key: &str) -> &'static SettingDescriptor {
        descriptor(key).unwrap_or_else(|| panic!("注册表里没有 {key}"))
    }

    #[test]
    fn registry_loads_and_is_self_consistent() {
        // 检查设置项和分类数量的下限，以及各项描述符的结构。
        assert!(descriptors().len() >= 130, "设置注册表意外缩减");
        assert!(categories().len() >= 18);
        let mut keys = std::collections::HashSet::new();
        for item in descriptors() {
            assert!(keys.insert(&item.key), "设置键重复：{}", item.key);
            assert!(
                is_category(&item.category),
                "{} 的分类不在分类表里",
                item.key
            );
            if item.value_type == SettingValueType::Enum {
                assert!(
                    item.options.as_ref().is_some_and(|o| !o.is_empty()),
                    "{} 是枚举却没有 options",
                    item.key
                );
            }
        }
    }

    /// 默认值本身必须是合法值，否则「恢复默认」会把设置写成非法状态。
    #[test]
    fn every_default_value_passes_its_own_validation() {
        for item in descriptors() {
            let coerced = coerce(item, &item.default_value.to_json())
                .unwrap_or_else(|e| panic!("{} 的默认值不合法: {e}", item.key));
            assert!(!coerced.clamped, "{} 的默认值落在 min/max 之外", item.key);
            assert_eq!(coerced.value, item.default_value, "{}", item.key);
        }
    }

    #[test]
    fn unset_settings_read_as_their_default() {
        let (_s_directory, s) = app_settings();
        let font = d("typography.fontSize");
        assert_eq!(s.read(font), font.default_value);
        assert_eq!(s.snapshot(font)["isDefault"], true);
    }

    #[test]
    fn customization_persists_and_resets_without_changing_other_preferences() {
        let (_settings_directory, settings) = app_settings();
        for (key, raw) in [
            ("appearance.uiFontSize", json!(16)),
            ("appearance.dark.foreground", json!("#aBc")),
            ("dashboard.panelGap", json!(28)),
            ("schedule.hourHeight", json!(96)),
        ] {
            let item = d(key);
            let expected = coerce(item, &raw).unwrap().value;
            settings.write(item, &expected);
            settings.flush().unwrap();
            let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(
                settings.store().file_path().to_path_buf(),
            ))));
            assert_eq!(reopened.read(item), expected);
            reopened.reset(item);
            reopened.flush().unwrap();
            assert_eq!(reopened.read(item), item.default_value);
            settings.store().reload().unwrap();
        }

        let notebook_mode = d("editorLayout.notebookMode");
        let notebook_line_style = d("editorLayout.notebookLineStyle");
        let other_preference = d("appearance.uiFontSize");
        let other_value = coerce(other_preference, &json!(18)).unwrap().value;
        settings.write(other_preference, &other_value);
        settings.write(
            notebook_mode,
            &coerce(notebook_mode, &json!(true)).unwrap().value,
        );
        settings.write(
            notebook_line_style,
            &coerce(notebook_line_style, &json!("dotted")).unwrap().value,
        );
        settings.flush().unwrap();

        let path = settings.store().file_path().to_path_buf();
        let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(path.clone()))));
        assert_eq!(reopened.read(notebook_mode), SettingValue::Bool(true));
        assert_eq!(
            reopened.read(notebook_line_style),
            SettingValue::Text("dotted".into())
        );
        assert_eq!(reopened.read(other_preference), other_value);

        reopened.reset(notebook_mode);
        reopened.reset(notebook_line_style);
        reopened.flush().unwrap();

        let reset = AppSettings::new(Arc::new(SettingsService::new(Some(path))));
        assert_eq!(reset.read(notebook_mode), SettingValue::Bool(false));
        assert_eq!(
            reset.read(notebook_line_style),
            SettingValue::Text("solid".into())
        );
        assert_eq!(reset.read(other_preference), other_value);
    }

    #[test]
    fn custom_colors_accept_auto_short_hex_and_rgb_but_reject_invalid_values() {
        let item = d("appearance.dark.foreground");
        for (input, expected) in [
            ("#aBc", "#aabbcc"),
            ("rgb(1, 12, 255)", "#010cff"),
            (" AUTO ", "auto"),
            ("", "auto"),
        ] {
            assert_eq!(
                coerce(item, &json!(input)).unwrap().value,
                SettingValue::Text(expected.into())
            );
        }
        for input in [
            json!("#xx1234"),
            json!("rgb(300,0,0)"),
            json!("rgb(1,2)"),
            json!("var(--unknown)"),
            json!(123),
        ] {
            assert!(coerce(item, &input).is_err(), "{input}");
        }
        let (_settings_directory, settings) = app_settings();
        settings
            .store()
            .set("app.appearance.dark.foreground", "invalid");
        assert_eq!(settings.read(item), item.default_value);
    }

    #[test]
    fn numeric_preferences_loaded_from_disk_obey_layout_bounds() {
        let (_settings_directory, settings) = app_settings();
        let item = d("scrollbar.width");
        for (raw, expected) in [("-200", 3.0), ("999999", 16.0)] {
            settings.store().set("app.scrollbar.width", raw);
            assert_eq!(settings.read(item), SettingValue::Number(expected));
        }
        for raw in ["NaN", "inf"] {
            settings.store().set("app.scrollbar.width", raw);
            assert_eq!(settings.read(item), item.default_value);
        }
    }

    #[test]
    fn accent_color_validates_persists_and_falls_back_for_older_settings() {
        let (_s_directory, s) = app_settings();
        let item = d("appearance.accentColor");
        assert_eq!(s.read(item), SettingValue::Text("#3b82f6".into()));
        let value = coerce(item, &json!(" #A5F ")).unwrap().value;
        assert_eq!(value, SettingValue::Text("#aa55ff".into()));
        for invalid in ["#abcd", "green", "var(--accent)", "#gggggg"] {
            assert!(coerce(item, &json!(invalid)).is_err());
        }
        s.write(item, &value);
        s.flush().unwrap();
        let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(
            s.store().file_path().to_path_buf(),
        ))));
        assert_eq!(reopened.read(item), value);
        reopened
            .store()
            .set("app.appearance.accentColor", "#22c55e");
        assert_eq!(reopened.read(item), SettingValue::Text("#22c55e".into()));
        reopened.store().set("app.appearance.accentColor", "broken");
        assert_eq!(reopened.read(item), item.default_value);
    }

    #[test]
    fn favorite_parent_display_defaults_false_and_persists_through_shared_settings() {
        let (_s_directory, s) = app_settings();
        let item = d("sidebar.showFavoriteParents");
        assert_eq!(item.value_type, SettingValueType::Boolean);
        assert_eq!(item.default_value, SettingValue::Bool(false));
        assert_eq!(s.read(item), SettingValue::Bool(false));
        assert_eq!(s.snapshot(item)["isDefault"], true);

        s.write(item, &SettingValue::Bool(true));
        assert_eq!(
            s.store().get("app.sidebar.showFavoriteParents"),
            Some("true".into())
        );
        s.flush().unwrap();
        let path = s.store().file_path().to_path_buf();
        let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(path))));
        assert_eq!(reopened.read(item), SettingValue::Bool(true));
        assert_eq!(reopened.snapshot(item)["isDefault"], false);
    }

    #[test]
    fn new_note_format_defaults_to_markdown_and_preserves_legacy_choices() {
        let (_s_directory, s) = app_settings();
        let item = d("editor.defaultDocumentFormat");
        assert_eq!(item.value_type, SettingValueType::Enum);
        assert_eq!(item.default_value, SettingValue::Text("md".into()));
        assert_eq!(s.default_document_extension(), ".md");

        s.store().set("app.editor.simpleDocumentMode", "false");
        assert_eq!(s.default_document_extension(), ".mc");
        s.write(item, &SettingValue::Text("md".into()));
        assert_eq!(s.default_document_extension(), ".md");
        assert_eq!(
            s.store().get("app.editor.simpleDocumentMode"),
            Some("false".into())
        );
        s.write(item, &SettingValue::Text("mc".into()));
        s.flush().unwrap();

        let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(
            s.store().file_path().to_path_buf(),
        ))));
        assert_eq!(reopened.default_document_extension(), ".mc");
        reopened.reset(item);
        assert_eq!(reopened.default_document_extension(), ".md");
        assert_eq!(
            reopened.store().get("app.editor.simpleDocumentMode"),
            Some("false".into())
        );

        let (_fresh_directory, fresh) = app_settings();
        fresh.write(d("editor.simpleDocumentMode"), &SettingValue::Bool(false));
        assert_eq!(fresh.default_document_extension(), ".md");
    }

    #[test]
    fn simple_document_mode_defaults_true_and_persists_through_shared_settings() {
        let (_s_directory, s) = app_settings();
        let item = d("editor.simpleDocumentMode");
        assert_eq!(item.value_type, SettingValueType::Boolean);
        assert_eq!(item.default_value, SettingValue::Bool(true));
        assert_eq!(s.read(item), SettingValue::Bool(true));
        assert_eq!(s.snapshot(item)["isDefault"], true);

        s.write(item, &SettingValue::Bool(false));
        assert_eq!(
            s.store().get("app.editor.simpleDocumentMode"),
            Some("false".into())
        );
        s.flush().unwrap();
        let path = s.store().file_path().to_path_buf();
        let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(path))));
        assert_eq!(reopened.read(item), SettingValue::Bool(false));
        assert_eq!(reopened.snapshot(item)["isDefault"], false);
    }

    #[test]
    fn inline_completion_defaults_off_but_an_explicit_opt_in_persists() {
        let (_s_directory, s) = app_settings();
        let item = d("ai.inlineCompletionEnabled");
        assert_eq!(item.value_type, SettingValueType::Boolean);
        assert_eq!(item.default_value, SettingValue::Bool(false));
        assert_eq!(s.read(item), SettingValue::Bool(false));

        s.write(item, &SettingValue::Bool(true));
        s.flush().unwrap();
        let path = s.store().file_path().to_path_buf();
        let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(path))));
        assert_eq!(reopened.read(item), SettingValue::Bool(true));
        assert_eq!(reopened.snapshot(item)["isDefault"], false);
    }

    #[test]
    fn write_then_read_round_trips_each_type() {
        let (_s_directory, s) = app_settings();
        for (key, value) in [
            ("typography.fontSize", SettingValue::Number(20.0)),
            ("appearance.themeMode", SettingValue::Text("dark".into())),
            ("background.enabled", SettingValue::Bool(true)),
            (
                "appearance.sidebarBackground",
                SettingValue::Text("#123456".into()),
            ),
        ] {
            let item = d(key);
            s.write(item, &value);
            assert_eq!(s.read(item), value, "{key}");
            assert_eq!(s.snapshot(item)["isDefault"], false, "{key}");
        }
    }

    /// 磁盘配置存在非法手工修改值时应回退至默认值，避免设置系统加载失败。
    #[test]
    fn corrupt_stored_values_fall_back_to_default() {
        let (_s_directory, s) = app_settings();
        for (key, junk) in [
            ("typography.fontSize", "不是数字"),
            ("background.enabled", "yes"),
            ("appearance.themeMode", "紫色"),
        ] {
            let item = d(key);
            s.store().set(&storage_key(key), junk);
            assert_eq!(s.read(item), item.default_value, "{key}");
        }
    }

    #[test]
    fn legacy_alpha_colors_keep_their_rgb_channels_after_reload() {
        let (_settings_directory, settings) = app_settings();
        let item = d("appearance.navigationBackground");
        for raw in ["#11223380", "rgba(17, 34, 51, 0.5)"] {
            settings.store().set(&storage_key(&item.key), raw);
            settings.flush().unwrap();
            let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(
                settings.store().file_path().to_path_buf(),
            ))));
            assert_eq!(reopened.read(item), SettingValue::Text("#112233".into()));
            assert_eq!(
                coerce(item, &json!(raw)).unwrap().value,
                reopened.read(item)
            );
        }
        for raw in ["rgba(17,34,51,2)", "rgba(17,34,51,NaN)", "#112233xx"] {
            assert!(coerce(item, &json!(raw)).is_err());
        }
    }

    #[test]
    fn reset_removes_the_key_so_upstream_default_changes_apply() {
        let (_s_directory, s) = app_settings();
        let item = d("typography.fontSize");
        s.write(item, &SettingValue::Number(24.0));
        s.reset(item);
        assert_eq!(
            s.store().get(&storage_key(&item.key)),
            None,
            "恢复默认应删键而不是写值"
        );
        assert_eq!(s.read(item), item.default_value);
    }

    #[test]
    fn numbers_are_clamped_and_report_it() {
        let item = d("typography.fontSize");
        let (min, max) = (item.min.unwrap(), item.max.unwrap());

        let high = coerce(item, &json!(max + 100.0)).unwrap();
        assert_eq!(high.value, SettingValue::Number(max));
        assert!(high.clamped, "钳过要如实上报，否则模型以为改成了它给的值");

        let low = coerce(item, &json!(min - 100.0)).unwrap();
        assert_eq!(low.value, SettingValue::Number(min));
        assert!(low.clamped);

        let ok = coerce(item, &json!(min)).unwrap();
        assert!(!ok.clamped);
    }

    /// 模型经常把数字写成字符串。
    #[test]
    fn numeric_strings_are_accepted() {
        let item = d("typography.fontSize");
        assert_eq!(
            coerce(item, &json!(" 18 ")).unwrap().value,
            SettingValue::Number(18.0)
        );
        assert!(coerce(item, &json!("大一点")).is_err());
        assert!(coerce(item, &json!(f64::NAN.to_string())).is_err());
    }

    /// step 只是 UI 的步进提示，TS 没有吸附，这里也不能自作主张。
    #[test]
    fn values_are_not_snapped_to_step() {
        let item = descriptors()
            .iter()
            .find(|d| d.step.is_some_and(|s| s > 1.0))
            .expect("总该有个带 step 的设置项");
        let off_grid = item.min.unwrap() + 1.0;
        assert_eq!(
            coerce(item, &json!(off_grid)).unwrap().value,
            SettingValue::Number(off_grid)
        );
    }

    #[test]
    fn enums_are_case_insensitive_but_stored_canonically() {
        let item = d("appearance.themeMode");
        assert_eq!(
            coerce(item, &json!("DARK")).unwrap().value,
            SettingValue::Text("dark".into())
        );
        let err = coerce(item, &json!("紫色")).unwrap_err();
        assert!(
            err.contains("light") && err.contains("dark"),
            "错误里要列出合法取值: {err}"
        );
    }

    #[test]
    fn booleans_accept_the_shapes_models_actually_send() {
        let item = d("background.enabled");
        for raw in [json!(true), json!("true"), json!("1"), json!(1)] {
            assert_eq!(
                coerce(item, &raw).unwrap().value,
                SettingValue::Bool(true),
                "{raw}"
            );
        }
        for raw in [json!(false), json!("false"), json!("0"), json!(0)] {
            assert_eq!(
                coerce(item, &raw).unwrap().value,
                SettingValue::Bool(false),
                "{raw}"
            );
        }
        assert!(coerce(item, &json!("开")).is_err());
    }

    #[test]
    fn search_matches_key_label_description_and_category() {
        assert!(search("fontSize")
            .iter()
            .any(|d| d.key == "typography.fontSize"));
        assert!(search("字号")
            .iter()
            .any(|d| d.key.starts_with("typography.")));
        assert!(!search("深色").is_empty(), "中文说明也该能搜到");
        assert!(search("外观").iter().any(|d| d.category == "appearance"));
        assert!(search("AI 对话外观")
            .iter()
            .any(|d| d.category == "assistant"));
        assert_eq!(search("   ").len(), descriptors().len(), "空查询返回全部");
        assert!(search("绝不可能存在的关键词").is_empty());
    }

    /// 快照里可选字段缺失时整个键不出现，免得模型把 null 读成"无限制"。
    #[test]
    fn snapshot_omits_absent_optional_fields() {
        let (_s_directory, s) = app_settings();
        let color = s.snapshot(d("appearance.sidebarBackground"));
        assert!(!color.as_object().unwrap().contains_key("min"));
        assert!(!color.as_object().unwrap().contains_key("options"));
        assert_eq!(color["type"], "color");

        let num = s.snapshot(d("typography.fontSize"));
        assert!(num["min"].is_number() && num["max"].is_number());
        assert_eq!(num["categoryLabel"], "正文排版");
    }

    #[test]
    fn descriptor_presentation_tracks_scoped_locale_and_falls_back_for_unknown_locale() {
        let theme = d("appearance.themeMode");
        assert_eq!(with_locale("zh-CN", || label(theme)), "主题模式");
        assert_eq!(with_locale("en", || label(theme)), "Theme mode");
        assert_eq!(with_locale("en-GB", || label(theme)), "Theme mode");
        assert_eq!(with_locale("fr-FR", || label(theme)), "主题模式");
        assert_eq!(with_locale("en", || option_label(theme, "dark")), "Dark");
        assert_eq!(with_locale("fr", || option_label(theme, "dark")), "深色");
        assert!(with_locale("en", || search("body text font size")
            .iter()
            .any(|item| item.key == "typography.fontSize")));
        let (_settings_directory, settings) = app_settings();
        let snapshot = with_locale("en", || settings.snapshot(theme));
        assert_eq!(snapshot["categoryLabel"], "Appearance and colors");
        assert_eq!(snapshot["options"][0], "light");
        assert_eq!(snapshot["optionLabels"]["dark"], "Dark");
        assert_eq!(
            with_locale("en", || category_label("typography")),
            Some("Typography")
        );
        assert_eq!(
            with_locale("fr", || category_label("typography")),
            Some("正文排版")
        );
    }

    #[test]
    fn setting_units_follow_locale_in_snapshots_and_leave_symbols_unchanged() {
        let (_settings_directory, settings) = app_settings();
        let seconds = d("recovery.intervalSeconds");
        assert_eq!(seconds.unit.as_deref(), Some("settings.units.seconds"));
        assert_eq!(with_locale("en", || unit("settings.units.seconds")), "s");
        assert_eq!(
            with_locale("zh-CN", || unit("settings.units.seconds")),
            "秒"
        );
        assert_eq!(
            with_locale("en", || settings.snapshot(seconds)["unit"].clone()),
            "s"
        );
        assert_eq!(
            with_locale("zh-CN", || settings.snapshot(seconds)["unit"].clone()),
            "秒"
        );
        assert_eq!(with_locale("en", || unit("px")), "px");
        assert_eq!(with_locale("en", || unit("settings.units.days")), "days");
        assert_eq!(with_locale("en", || unit("settings.units.minutes")), "min");
        assert_eq!(with_locale("en", || unit("settings.units.rows")), "rows");
    }

    #[test]
    fn language_setting_persists_its_stable_locale_value() {
        let (_settings_directory, settings) = app_settings();
        let language = d("general.language");
        assert_eq!(language.default_value, SettingValue::Text("zh-CN".into()));

        let english = coerce(language, &json!("en")).unwrap().value;
        settings.write(language, &english);
        assert_eq!(
            settings.store().get("app.general.language"),
            Some("en".into())
        );
        settings.flush().unwrap();

        let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(
            settings.store().file_path().to_path_buf(),
        ))));
        assert_eq!(reopened.read(language), SettingValue::Text("en".into()));
        assert_eq!(reopened.language(), "en");
        assert_eq!(
            with_locale("en", || reopened.snapshot(language)["label"]
                .as_str()
                .unwrap()
                .to_owned()),
            "Interface language"
        );
        assert_eq!(
            with_locale("zh-CN", || reopened.snapshot(language)["label"]
                .as_str()
                .unwrap()
                .to_owned()),
            "界面语言"
        );
        reopened
            .store()
            .set("app.general.language", "unsupported-locale");
        assert_eq!(reopened.language(), mochi_i18n::DEFAULT_LOCALE);
    }

    #[test]
    fn coercion_and_serde_errors_use_the_active_locale() {
        let font_size = d("typography.fontSize");
        let english_error = with_locale("en", || coerce(font_size, &json!("large")).unwrap_err());
        assert!(english_error.contains("font size"), "{english_error}");
        assert!(english_error.contains("needs a number"), "{english_error}");

        let chinese_error =
            with_locale("zh-CN", || coerce(font_size, &json!("large")).unwrap_err());
        assert!(chinese_error.contains("字号"), "{chinese_error}");
        assert!(chinese_error.contains("需要数字"), "{chinese_error}");

        let serde_error = with_locale("en", || {
            serde_json::from_value::<SettingValue>(json!([]))
                .unwrap_err()
                .to_string()
        });
        assert!(
            serde_error.contains("Unsupported setting value type"),
            "{serde_error}"
        );
    }

    /// 整数序列化结果应为 1000，不应带小数部分输出为 1000.0。
    #[test]
    fn integral_numbers_serialize_without_a_fraction() {
        assert_eq!(SettingValue::Number(1000.0).to_json().to_string(), "1000");
        assert_eq!(SettingValue::Number(1000.0).to_storage(), "1000");
        assert_eq!(SettingValue::Number(1.5).to_json().to_string(), "1.5");
    }
}
