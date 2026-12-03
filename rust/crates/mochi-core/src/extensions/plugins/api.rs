//! 插件 API 稳定性契约。
//!
//! | 分类 | 含义 |
//! | --- | --- |
//! | Stable | 正式支持；遵循语义化版本，同一主版本内不做破坏性修改 |
//! | Proposed | 实验性能力；插件必须在清单 `enabledApiProposals` 中显式启用，可能在次版本中变化 |
//! | Internal | 运行库内部使用；插件代码无法直接调用（原生桥在插件代码运行前就被收回） |
//! | Deprecated | 计划移除；仍可使用但会记录警告，并给出替代方案与移除版本 |
//!
//! 插件在清单 `engines.inkcoveApi` 中声明支持的 API 版本范围。宿主在**激活前**检查：
//! 若 API 版本不满足、启用了未知提案或使用了已移除的 API，均直接拒绝加载，避免留到运行时才报错。
use anyhow::{bail, Result};

/// 插件 API 版本。新增 Stable 能力递增次版本；破坏性修改递增主版本。
pub const API_VERSION: &str = "1.2.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stability {
    Stable,
    /// 需要在 `enabledApiProposals` 中启用的提案名。
    Proposed(&'static str),
    Internal,
    Deprecated(&'static Deprecation),
}

impl Stability {
    pub fn label(self) -> &'static str {
        match self {
            Stability::Stable => "Stable",
            Stability::Proposed(_) => "Proposed",
            Stability::Internal => "Internal",
            Stability::Deprecated(_) => "Deprecated",
        }
    }
}

/// 实验性 API 提案。
#[derive(Debug, Clone, Copy)]
pub struct Proposal {
    pub name: &'static str,
    pub description: &'static str,
}

pub const PROPOSALS: &[Proposal] = &[
    Proposal {
        name: "aiRun",
        description: "inkcove.ai.run：在插件中无界面运行一轮 Inkcove AI Agent（消耗用户的模型额度），用于编排多步与多 Agent 流水线",
    },
    Proposal {
        name: "hooksAround",
        description: "inkcove.hooks.use 的 around 中间件：包裹拦截器链的后续部分并改写其结果",
    },
];

/// 一项弃用的 API。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deprecation {
    /// 旧写法（JavaScript 表达式前缀），`inkcove-plugin migrate` 据此改写源码。
    pub api: &'static str,
    pub replacement: &'static str,
    pub since: &'static str,
    /// 计划移除的 API 版本；达到后插件激活前即被拒绝。
    pub removal: &'static str,
    pub note: &'static str,
}

pub const DEPRECATIONS: &[Deprecation] = &[
    Deprecation {
        api: "inkcove.ui.refreshView(",
        replacement: "inkcove.ui.refresh(",
        since: "1.2.0",
        removal: "2.0.0",
        note: "按视图 id 刷新改名为 inkcove.ui.refresh(id)；更推荐保存 registerView 返回的句柄并调用 view.refresh()",
    },
    Deprecation {
        api: "inkcove.hooks.intercept(",
        replacement: "inkcove.hooks.use(",
        since: "1.2.0",
        removal: "2.0.0",
        note: "intercept(name, fn, { priority }) 等价于 use(name, { before: fn, priority })",
    },
    Deprecation {
        api: "mochi.ui.refreshView(",
        replacement: "inkcove.ui.refresh(",
        since: "1.2.0",
        removal: "2.0.0",
        note: "按视图 id 刷新改名为 inkcove.ui.refresh(id)；更推荐保存 registerView 返回的句柄并调用 view.refresh()",
    },
    Deprecation {
        api: "mochi.hooks.intercept(",
        replacement: "inkcove.hooks.use(",
        since: "1.2.0",
        removal: "2.0.0",
        note: "intercept(name, fn, { priority }) 等价于 use(name, { before: fn, priority })；迁移工具会改写为 use(name, { before: fn })，原第三个参数的 priority 需要手动并入",
    },
];

/// 激活前的兼容性检查：API 版本范围与提案名。
pub fn check_compatibility(api_requirement: &str, proposals: &[String]) -> Result<()> {
    if !api_requirement.trim().is_empty() && !super::version_satisfies(API_VERSION, api_requirement)
    {
        bail!(
            "插件需要插件 API {}，当前Inkcove提供 {API_VERSION}",
            api_requirement.trim()
        );
    }
    for name in proposals {
        if !PROPOSALS.iter().any(|p| p.name == name) {
            bail!(
                "未知的 API 提案 {name}；可用：{}",
                PROPOSALS
                    .iter()
                    .map(|p| p.name)
                    .collect::<Vec<_>>()
                    .join("、")
            );
        }
    }
    Ok(())
}

/// 源码中仍在使用的弃用 API：`(行号, 弃用项)`。已到移除版本的项由调用方拒绝。
pub fn deprecated_usages(source: &str) -> Vec<(usize, &'static Deprecation)> {
    let mut out = Vec::new();
    for (index, line) in source.lines().enumerate() {
        for deprecation in DEPRECATIONS {
            if line.contains(deprecation.api) {
                out.push((index + 1, deprecation));
            }
        }
    }
    out
}

/// 弃用项是否已经到了移除版本。
pub fn removed(deprecation: &Deprecation) -> bool {
    super::version_satisfies(API_VERSION, &format!(">={}", deprecation.removal))
}

/// 自动迁移：把弃用写法改为替代写法，返回改写后的源码与改动处数。
pub fn migrate_source(source: &str) -> (String, usize) {
    let mut text = source.to_owned();
    let mut count = 0;
    for deprecation in DEPRECATIONS {
        let hits = text.matches(deprecation.api).count();
        if hits == 0 {
            continue;
        }
        count += hits;
        if deprecation.api.ends_with(".hooks.intercept(") {
            text = migrate_intercept(&text, deprecation.api);
        } else {
            text = text.replace(deprecation.api, deprecation.replacement);
        }
    }
    (text, count)
}

/// `mochi.hooks.intercept(name, fn` → `mochi.hooks.use(name, { before: fn })`。
/// 只改写参数能可靠切分的调用；第三个参数（选项）保留在 `before` 之后。
fn migrate_intercept(source: &str, needle: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find(needle) {
        out.push_str(&rest[..start]);
        let args_start = start + needle.len();
        let Some((args, consumed)) = split_call_args(&rest[args_start..]) else {
            out.push_str(&rest[start..args_start]);
            rest = &rest[args_start..];
            continue;
        };
        if args.len() < 2 {
            out.push_str(&rest[start..args_start + consumed]);
        } else {
            let options = args
                .get(2)
                .map(|o| {
                    let inner = o
                        .trim()
                        .trim_start_matches('{')
                        .trim_end_matches('}')
                        .trim();
                    if inner.is_empty() {
                        String::new()
                    } else {
                        format!(", {inner}")
                    }
                })
                .unwrap_or_default();
            out.push_str(&format!(
                "inkcove.hooks.use({}, {{ before: {}{options} }})",
                args[0].trim(),
                args[1].trim()
            ));
        }
        rest = &rest[args_start + consumed..];
    }
    out.push_str(rest);
    out
}

/// 从 `(` 之后切分顶层参数，返回参数与消耗的字节数（含右括号）。
fn split_call_args(text: &str) -> Option<(Vec<String>, usize)> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut args = Vec::new();
    let mut current = String::new();
    for (index, ch) in text.char_indices() {
        if let Some(q) = quote {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' if depth > 0 => {
                depth -= 1;
                current.push(ch);
            }
            ')' => {
                if !current.trim().is_empty() {
                    args.push(current);
                }
                return Some((args, index + 1));
            }
            ',' if depth == 0 => args.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatibility_and_migration() {
        assert!(check_compatibility("^1.0", &[]).is_ok());
        assert!(check_compatibility(">=1.2", &["aiRun".into()]).is_ok());
        assert!(check_compatibility("^2.0", &[]).is_err());
        assert!(check_compatibility("", &["warpDrive".into()]).is_err());
        let source = "mochi.ui.refreshView('board');\nmochi.hooks.intercept('document.willSave', (p, ctx) => { return { ...p, content: f(p.content) }; }, { priority: 5 });\nmochi.hooks.intercept('ai.willSendMessage', fn);";
        assert_eq!(deprecated_usages(source).len(), 3);
        let (migrated, count) = migrate_source(source);
        assert_eq!(count, 3);
        assert!(migrated.contains("inkcove.ui.refresh('board')"));
        assert!(migrated.contains(
            "inkcove.hooks.use('document.willSave', { before: (p, ctx) => { return { ...p, content: f(p.content) }; }, priority: 5 })"
        ));
        assert!(migrated.contains("inkcove.hooks.use('ai.willSendMessage', { before: fn })"));
        assert!(deprecated_usages(&migrated).is_empty());
        assert!(!removed(&DEPRECATIONS[0]));
    }
}
