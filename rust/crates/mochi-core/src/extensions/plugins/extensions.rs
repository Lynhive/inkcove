//! 扩展平台 2.0 的清单贡献点：AI 工作流（Agent、上下文、模型、工作流节点）、
//! 可替换服务（搜索、预览、格式化）与外观（主题、图标包、语法高亮、布局预设）。
//!
//! 这些贡献点都是静态声明：宿主无需运行插件就能列出它们，按需激活插件后再调用。
use super::{valid_local_name, validate_relative, Manifest, Permission};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// 插件提供的 AI Agent：出现在 AI 面板的 Agent 选择中。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentContribution {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// 相对插件目录的 Markdown 指令文件，追加到Inkcove系统提示词之后。
    pub instructions: String,
    /// 允许使用的工具名（原生工具名或本插件 AI 工具名）；为空时沿用默认 Agent 的工具。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// 预先加载的 Skill（名称或 id）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// 使用本插件的模型提供方（`aiModelProviders` 中的 id）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model_provider: String,
    /// 模型名；为空时使用提供方的第一个模型或用户当前模型。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<usize>,
}

/// 通用的服务提供方声明（上下文、搜索）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderContribution {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProviderContribution {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowNodeContribution {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// 新建节点时的默认输入（可含 `{{ $input.x }}` 引用）。
    #[serde(default)]
    pub inputs: Value,
    /// 新建节点时的默认配置。
    #[serde(default)]
    pub config: Value,
}

/// 按扩展名提供能力的服务（预览、格式化）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileProviderContribution {
    pub id: String,
    pub title: String,
    /// 小写、带点，如 `.csv`。
    pub extensions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeContribution {
    pub id: String,
    pub label: String,
    /// 深色主题还是浅色主题。
    #[serde(default)]
    pub dark: bool,
    /// 主题令牌 → `#rrggbb`。令牌见 [`THEME_TOKENS`]。
    pub colors: BTreeMap<String, String>,
}

/// 插件主题可以覆盖的颜色令牌。
pub const THEME_TOKENS: &[&str] = &[
    "background",
    "foreground",
    "muted",
    "surface",
    "surfaceMuted",
    "surfaceElevated",
    "border",
    "accent",
    "accentForeground",
    "danger",
    "warning",
    "navigationBackground",
    "sidebarBackground",
    "mainBackground",
    "aiPanelBackground",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IconPackContribution {
    pub id: String,
    pub label: String,
    /// 图标名（Lucide 名称，如 `Folder`）→ 插件包内的 SVG 文件（24×24 视图盒、描边路径）。
    pub icons: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyntaxContribution {
    /// 代码块语言名（小写），如 `toml`。
    pub language: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// 按顺序匹配的规则；先匹配到的优先。
    pub rules: Vec<SyntaxRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyntaxRule {
    /// 令牌种类，见 [`SYNTAX_TOKENS`]。
    pub token: String,
    /// 正则表达式（Rust `regex` 语法，不支持回溯引用）。
    pub pattern: String,
}

pub const SYNTAX_TOKENS: &[&str] = &[
    "keyword",
    "string",
    "comment",
    "number",
    "type",
    "function",
    "operator",
    "punctuation",
    "variable",
    "constant",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutContribution {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// 应用时写入的设置。只允许 [`LAYOUT_SETTING_PREFIXES`] 开头的外观与布局设置。
    pub settings: BTreeMap<String, Value>,
}

/// 布局预设可以修改的设置前缀：只有外观与布局，不能改权限、AI 或同步设置。
pub const LAYOUT_SETTING_PREFIXES: &[&str] = &[
    "appearance.",
    "chrome.",
    "layout.",
    "editor.font",
    "editor.lineHeight",
    "navigation.",
];

/// 校验扩展平台 2.0 的贡献点。
pub(super) fn validate(m: &Manifest) -> Result<()> {
    let Some(c) = &m.contributes else {
        return Ok(());
    };
    let needs = |permission: Permission, what: &str| -> Result<()> {
        if !m.has_permission(&permission) {
            bail!("{what}需要 {} 权限", permission.wire());
        }
        Ok(())
    };
    let unique = |ids: &mut BTreeSet<String>, id: &str, what: &str| -> Result<()> {
        if !valid_local_name(id) || !ids.insert(id.to_owned()) {
            bail!("{what} ID 无效或重复：{id}");
        }
        Ok(())
    };
    let mut ids = BTreeSet::new();
    for agent in &c.ai_agents {
        unique(&mut ids, &agent.id, "AI Agent")?;
        if agent.name.trim().is_empty() {
            bail!("AI Agent {} 缺少名称", agent.id);
        }
        validate_relative(&agent.instructions)?;
        if !agent.instructions.ends_with(".md") {
            bail!("AI Agent {} 的 instructions 必须是 .md 文件", agent.id);
        }
        if !agent.model_provider.is_empty()
            && !c
                .ai_model_providers
                .iter()
                .any(|p| p.id == agent.model_provider)
        {
            bail!(
                "AI Agent {} 引用了未声明的模型提供方 {}",
                agent.id,
                agent.model_provider
            );
        }
    }
    let mut ids = BTreeSet::new();
    for provider in &c.ai_context_providers {
        unique(&mut ids, &provider.id, "AI 上下文提供方")?;
    }
    if !c.ai_context_providers.is_empty() {
        needs(Permission::AiRead, "提供 AI 上下文")?;
    }
    let mut ids = BTreeSet::new();
    for provider in &c.ai_model_providers {
        unique(&mut ids, &provider.id, "模型提供方")?;
        if provider.models.is_empty() || provider.models.iter().any(|m| m.trim().is_empty()) {
            bail!("模型提供方 {} 必须列出模型名", provider.id);
        }
    }
    if !c.ai_model_providers.is_empty() {
        needs(Permission::AiWrite, "提供 AI 模型")?;
        needs(Permission::Network, "提供 AI 模型")?;
    }
    let mut ids = BTreeSet::new();
    for node in &c.workflow_nodes {
        unique(&mut ids, &node.id, "工作流节点")?;
        if node.title.trim().is_empty() {
            bail!("工作流节点 {} 缺少标题", node.id);
        }
    }
    let mut ids = BTreeSet::new();
    for provider in &c.search_providers {
        unique(&mut ids, &provider.id, "搜索提供方")?;
    }
    for list in [&c.preview_providers, &c.formatters] {
        let mut ids = BTreeSet::new();
        for provider in list {
            unique(&mut ids, &provider.id, "文件服务提供方")?;
            if provider.extensions.is_empty()
                || provider.extensions.iter().any(|e| {
                    !e.starts_with('.')
                        || e.len() < 2
                        || e.len() > 16
                        || !e[1..]
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                })
            {
                bail!("{} 的 extensions 必须是小写扩展名，如 .csv", provider.id);
            }
        }
    }
    if !c.search_providers.is_empty() || !c.preview_providers.is_empty() || !c.formatters.is_empty()
    {
        needs(Permission::WorkspaceRead, "提供搜索、预览或格式化")?;
    }
    let mut ids = BTreeSet::new();
    for theme in &c.themes {
        unique(&mut ids, &theme.id, "主题")?;
        if theme.colors.is_empty() {
            bail!("主题 {} 没有任何颜色", theme.id);
        }
        for (token, color) in &theme.colors {
            if !THEME_TOKENS.contains(&token.as_str()) {
                bail!("主题 {} 使用了未知令牌 {token}", theme.id);
            }
            if parse_color(color).is_none() {
                bail!("主题 {} 的 {token} 不是 #rrggbb 颜色：{color}", theme.id);
            }
        }
    }
    let mut ids = BTreeSet::new();
    for pack in &c.icon_packs {
        unique(&mut ids, &pack.id, "图标包")?;
        if pack.icons.is_empty() || pack.icons.len() > 2000 {
            bail!("图标包 {} 的图标数量应为 1–2000", pack.id);
        }
        for file in pack.icons.values() {
            validate_relative(file)?;
            if !file.ends_with(".svg") {
                bail!("图标包 {} 只接受 .svg 文件：{file}", pack.id);
            }
        }
    }
    let mut languages = BTreeSet::new();
    for syntax in &c.syntaxes {
        if !valid_local_name(&syntax.language)
            || syntax.language.chars().any(|c| c.is_ascii_uppercase())
            || !languages.insert(syntax.language.clone())
        {
            bail!("语法高亮语言名无效或重复：{}", syntax.language);
        }
        if syntax.rules.is_empty() || syntax.rules.len() > 64 {
            bail!("语法 {} 的规则数量应为 1–64", syntax.language);
        }
        for rule in &syntax.rules {
            if !SYNTAX_TOKENS.contains(&rule.token.as_str()) {
                bail!("语法 {} 使用了未知令牌 {}", syntax.language, rule.token);
            }
            if rule.pattern.len() > 512 {
                bail!("语法 {} 的规则过长", syntax.language);
            }
            regex::RegexBuilder::new(&rule.pattern)
                .size_limit(1 << 20)
                .build()
                .map_err(|e| anyhow::anyhow!("语法 {} 的正则无效：{e}", syntax.language))?;
        }
    }
    let mut ids = BTreeSet::new();
    for layout in &c.layouts {
        unique(&mut ids, &layout.id, "布局预设")?;
        if layout.settings.is_empty() {
            bail!("布局预设 {} 没有任何设置", layout.id);
        }
        for key in layout.settings.keys() {
            if !LAYOUT_SETTING_PREFIXES.iter().any(|p| key.starts_with(p)) {
                bail!(
                    "布局预设 {} 不能修改 {key}：只允许 {}",
                    layout.id,
                    LAYOUT_SETTING_PREFIXES.join("、")
                );
            }
        }
    }
    let needs_code = !c.ai_context_providers.is_empty()
        || !c.ai_model_providers.is_empty()
        || !c.workflow_nodes.is_empty()
        || !c.search_providers.is_empty()
        || !c.preview_providers.is_empty()
        || !c.formatters.is_empty();
    if needs_code && m.main.is_none() {
        bail!("提供 AI、工作流、搜索、预览或格式化服务的插件必须提供 main 入口");
    }
    Ok(())
}

/// `#rgb` / `#rrggbb` → `0xRRGGBB`。
pub fn parse_color(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    if !trimmed.starts_with('#') || !matches!(trimmed.len(), 4 | 7) {
        return None;
    }
    crate::color::parse_hex_rgb(trimmed)
}
