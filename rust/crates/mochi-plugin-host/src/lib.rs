//! Inkcove第三方代码插件宿主（插件清单 v3）。
//!
//! # 架构
//!
//! ```text
//!  界面线程 (mochi-app)                插件宿主                       每插件一个隔离线程
//!  ───────────────────        ─────────────────────────        ─────────────────────────
//!  emit / filter  ─────────▶  路由：订阅表、拦截器链   ───Job──▶  QuickJS 运行时 + prelude.js
//!  execute_command            懒激活、依赖、熔断                  inkcove.* API
//!  drain_requests ◀── UiRequest ◀── 宿主操作权限门 ◀─__host.call── 插件代码
//!                              │
//!                              └─▶ HostServices（原生工具注册表：文件、文档、日程…）
//! ```
//!
//! - 插件以 JavaScript（CommonJS）编写，运行在独立的 QuickJS 堆中：每个插件有内存上限、
//!   CPU 时间片和超时熔断，互相之间、与界面之间都不共享对象。
//! - 所有能力都经同一个原生入口 `__host.call(op, json)` 进入宿主，由 [`catalog::OPS`]
//!   与插件清单 `permissions` 逐次检查；工作区操作进一步经过用户的 AI 路径权限与审批。
//! - 在 [`catalog::HOOKS`] 登记钩子，在对应位置调用 [`PluginHost::emit`] 或 [`PluginHost::filter`]，并同步更新插件手册、AI Skill 和 `inkcove.d.ts`。
//!
//! 开发者手册见仓库 `plugins/docs/`。
pub mod ai_bridge;
pub mod ai_workflow;
pub mod catalog;
pub mod devtools;
mod host;
mod isolate;
pub mod registry;
pub mod services;
pub mod storage;
pub mod trust;
mod when_cache;

pub use ai_workflow::{ContextBlock, PluginAgent, PluginModelClient, PolicyRunner};
pub use host::{FilterOutcome, HostOptions, PluginHost, UsageReport, WeakPluginHost};
pub use registry::{
    AiSkillEntry, AiToolEntry, Alignment, CommandEntry, KeyBinding, LogLevel, LogLine, MenuEntry,
    PluginInfo, PluginState, Registry, ServiceEntry, StatusItem, UiRequest, ViewEntry,
};
pub use services::{HostServices, ModelFactory, RegistryServices};

/// 插件 API 的 TypeScript 声明，随宿主版本发布（`inkcove-plugin types` 输出）。
pub const TYPESCRIPT_DECLARATIONS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../plugins/sdk/inkcove.d.ts"
));

#[inline]
pub(crate) fn is_en() -> bool {
    mochi_core::mochi_i18n::is_english()
}

#[inline]
pub(crate) fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    mochi_core::mochi_i18n::pick(zh, en)
}

#[cfg(test)]
mod tests;
