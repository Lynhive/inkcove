//! 外部 Agent 本地会话日志的自动发现、索引与只读解析。
//!
//! 严格遵循「仅查看」契约：
//! - 所有文件读取与 SQLite 连接均以只读方式打开，绝不修改任何外部 Agent 目录；
//! - 解析后的 [`AiConversation`] / [`AiSessionMeta`] 仅在内存展示，绝不写入墨池自身的 `.mochi/ai-sessions`。

mod common;
mod parsers_cli;
mod parsers_ide;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use super::session::{AiConversation, AiProject, AiSessionMeta};

pub use common::expand_user_paths;

/// 支持切换查看的外部本地 Agent 类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExternalAgentKind {
    Codex,
    ClaudeCode,
    Cursor,
    Antigravity,
    GrokBuild,
    ZCode,
    DeepseekHarness,
    KimiCode,
    WorkBuddy,
}

impl ExternalAgentKind {
    pub const ALL: [ExternalAgentKind; 9] = [
        ExternalAgentKind::Codex,
        ExternalAgentKind::ClaudeCode,
        ExternalAgentKind::Cursor,
        ExternalAgentKind::Antigravity,
        ExternalAgentKind::GrokBuild,
        ExternalAgentKind::ZCode,
        ExternalAgentKind::DeepseekHarness,
        ExternalAgentKind::KimiCode,
        ExternalAgentKind::WorkBuddy,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::ClaudeCode => "claude-code",
            Self::Cursor => "cursor",
            Self::Antigravity => "antigravity",
            Self::GrokBuild => "grok-build",
            Self::ZCode => "zcode",
            Self::DeepseekHarness => "deepseek-harness",
            Self::KimiCode => "kimi-code",
            Self::WorkBuddy => "workbuddy",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        let normalized = id.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|kind| kind.id() == normalized.as_str())
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::ClaudeCode => "Claude Code",
            Self::Cursor => "Cursor",
            Self::Antigravity => "Antigravity",
            Self::GrokBuild => "Grok Build",
            Self::ZCode => "ZCode",
            Self::DeepseekHarness => "DeepSeek Harness",
            Self::KimiCode => "Kimi Code",
            Self::WorkBuddy => "WorkBuddy",
        }
    }

    pub const fn setting_key(self) -> &'static str {
        match self {
            Self::Codex => "ai.externalAgentPath.codex",
            Self::ClaudeCode => "ai.externalAgentPath.claudeCode",
            Self::Cursor => "ai.externalAgentPath.cursor",
            Self::Antigravity => "ai.externalAgentPath.antigravity",
            Self::GrokBuild => "ai.externalAgentPath.grokBuild",
            Self::ZCode => "ai.externalAgentPath.zcode",
            Self::DeepseekHarness => "ai.externalAgentPath.deepseekHarness",
            Self::KimiCode => "ai.externalAgentPath.kimiCode",
            Self::WorkBuddy => "ai.externalAgentPath.workBuddy",
        }
    }

    pub fn from_setting_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.setting_key() == key)
    }

    pub const fn default_path_hint(self) -> &'static str {
        match self {
            Self::Codex => "~/.codex",
            Self::ClaudeCode => "~/.claude",
            Self::Cursor => "~/.cursor; %APPDATA%\\Cursor\\User\\globalStorage",
            Self::Antigravity => "~/.gemini/antigravity",
            Self::GrokBuild => "~/.grok",
            Self::ZCode => "~/.zcode",
            Self::DeepseekHarness => "~/.dsh",
            Self::KimiCode => "~/.kimi-code; ~/.kimi",
            Self::WorkBuddy => "~/.workbuddy; ~/WorkBuddy",
        }
    }

    /// 返回当前系统下自动探测的候选日志根目录或文件。
    pub fn default_roots(self) -> Vec<PathBuf> {
        let home = common::user_home_dir();
        let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
        let local_appdata = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let mut out = Vec::new();
        let mut push = |opt: Option<PathBuf>| {
            if let Some(p) = opt {
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        };

        match self {
            Self::Codex => {
                if let Some(env_home) = std::env::var_os("CODEX_HOME") {
                    push(Some(PathBuf::from(env_home)));
                }
                push(home.as_ref().map(|h| h.join(".codex")));
            }
            Self::ClaudeCode => {
                if let Some(env_dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
                    push(Some(PathBuf::from(env_dir)));
                }
                push(home.as_ref().map(|h| h.join(".claude")));
            }
            Self::Cursor => {
                push(home.as_ref().map(|h| h.join(".cursor")));
                push(
                    appdata
                        .as_ref()
                        .map(|a| a.join("Cursor").join("User").join("globalStorage")),
                );
            }
            Self::Antigravity => {
                push(home.as_ref().map(|h| h.join(".gemini").join("antigravity")));
            }
            Self::GrokBuild => {
                push(home.as_ref().map(|h| h.join(".grok")));
            }
            Self::ZCode => {
                push(home.as_ref().map(|h| h.join(".zcode")));
                push(appdata.as_ref().map(|a| a.join("zcode")));
            }
            Self::DeepseekHarness => {
                push(home.as_ref().map(|h| h.join(".dsh")));
                push(
                    appdata
                        .as_ref()
                        .map(|a| a.join("@deepseek-ai").join("dsh-desktop")),
                );
            }
            Self::KimiCode => {
                push(home.as_ref().map(|h| h.join(".kimi-code")));
                push(home.as_ref().map(|h| h.join(".kimi")));
                push(local_appdata.as_ref().map(|a| a.join("kimi-code")));
                push(appdata.as_ref().map(|a| a.join("kimi-code")));
            }
            Self::WorkBuddy => {
                push(home.as_ref().map(|h| h.join(".workbuddy")));
                push(home.as_ref().map(|h| h.join("WorkBuddy")));
                push(appdata.as_ref().map(|a| a.join("WorkBuddy")));
            }
        }
        out
    }
}

/// 定位单条外部会话的数据源描述，供点击会话时按需 O(1) 异步加载完整对话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalSessionLocator {
    File {
        path: PathBuf,
        title: String,
        cwd: Option<String>,
        created_at: i64,
        updated_at: i64,
    },
    ZCodeDb {
        db_path: PathBuf,
        session_id: String,
        title: String,
        directory: Option<String>,
        created_at: i64,
        updated_at: i64,
    },
    CursorStateDb {
        db_path: PathBuf,
        composer_id: String,
        title: String,
        updated_at: i64,
    },
}

impl ExternalSessionLocator {
    pub fn source_path(&self) -> &Path {
        match self {
            Self::File { path, .. } => path.as_path(),
            Self::ZCodeDb { db_path, .. } => db_path.as_path(),
            Self::CursorStateDb { db_path, .. } => db_path.as_path(),
        }
    }

    pub fn cwd(&self) -> Option<&str> {
        match self {
            Self::File { cwd, .. } => cwd.as_deref(),
            Self::ZCodeDb { directory, .. } => directory.as_deref(),
            Self::CursorStateDb { .. } => None,
        }
    }
}

/// 单个外部 Agent 的会话索引快照。
#[derive(Debug, Clone)]
pub struct ExternalAgentIndex {
    pub kind: ExternalAgentKind,
    /// 用户在设置中手动配置的路径（展开后），未填写时为空。
    pub configured_paths: Vec<PathBuf>,
    /// 实际存在且参与扫描的路径列表；若为空则表示未检测到有效目录。
    pub resolved_paths: Vec<PathBuf>,
    pub projects: Vec<AiProject>,
    pub sessions: Vec<AiSessionMeta>,
    pub locators: HashMap<String, ExternalSessionLocator>,
}

impl ExternalAgentIndex {
    pub fn empty(kind: ExternalAgentKind) -> Self {
        Self {
            kind,
            configured_paths: Vec::new(),
            resolved_paths: Vec::new(),
            projects: Vec::new(),
            sessions: Vec::new(),
            locators: HashMap::new(),
        }
    }

    pub fn is_path_missing(&self) -> bool {
        self.resolved_paths.is_empty()
    }

    pub fn source_summary(&self) -> String {
        if let Some(first) = self.resolved_paths.first() {
            if self.resolved_paths.len() == 1 {
                first.to_string_lossy().into_owned()
            } else {
                format!(
                    "{} (+{})",
                    first.to_string_lossy(),
                    self.resolved_paths.len() - 1
                )
            }
        } else if let Some(first) = self.configured_paths.first() {
            format!("路径不存在：{}", first.to_string_lossy())
        } else {
            format!("未找到默认目录（{}）", self.kind.default_path_hint())
        }
    }
}

/// 异步扫描指定外部 Agent 的会话列表索引。
///
/// 若 `custom_path` 非空，仅扫描用户手动填写的路径；否则自动扫描默认目录。
pub fn discover_agent_index(
    kind: ExternalAgentKind,
    custom_path: Option<&str>,
    cancel: &AtomicBool,
) -> Result<ExternalAgentIndex> {
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }

    let configured_paths = custom_path
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
        .map(common::expand_user_paths)
        .unwrap_or_default();

    let candidate_paths = if configured_paths.is_empty() {
        kind.default_roots()
    } else {
        configured_paths.clone()
    };

    let resolved_paths: Vec<PathBuf> = candidate_paths
        .into_iter()
        .filter(|path| path.exists())
        .collect();

    let mut index = ExternalAgentIndex {
        kind,
        configured_paths,
        resolved_paths: resolved_paths.clone(),
        projects: Vec::new(),
        sessions: Vec::new(),
        locators: HashMap::new(),
    };

    if resolved_paths.is_empty() {
        return Ok(index);
    }

    let mut builder = common::IndexBuilder::default();
    match kind {
        ExternalAgentKind::Codex => {
            parsers_cli::discover_codex(&resolved_paths, &mut builder, cancel)?;
        }
        ExternalAgentKind::ClaudeCode => {
            parsers_cli::discover_claude_code(&resolved_paths, &mut builder, cancel)?;
        }
        ExternalAgentKind::Cursor => {
            parsers_ide::discover_cursor(&resolved_paths, &mut builder, cancel)?;
        }
        ExternalAgentKind::Antigravity => {
            parsers_ide::discover_antigravity(&resolved_paths, &mut builder, cancel)?;
        }
        ExternalAgentKind::GrokBuild => {
            parsers_cli::discover_grok_build(&resolved_paths, &mut builder, cancel)?;
        }
        ExternalAgentKind::ZCode => {
            parsers_cli::discover_zcode(&resolved_paths, &mut builder, cancel)?;
        }
        ExternalAgentKind::DeepseekHarness => {
            parsers_ide::discover_deepseek_harness(&resolved_paths, &mut builder, cancel)?;
        }
        ExternalAgentKind::KimiCode => {
            parsers_ide::discover_kimi_code(&resolved_paths, &mut builder, cancel)?;
        }
        ExternalAgentKind::WorkBuddy => {
            parsers_ide::discover_workbuddy(&resolved_paths, &mut builder, cancel)?;
        }
    }

    // 若用户填写了自定义路径，但专用目录结构下没有命中任何会话，回退扫描通用日志/JSONL 文件。
    if builder.is_empty() && !index.configured_paths.is_empty() {
        parsers_ide::discover_generic_files(&resolved_paths, &mut builder, cancel)?;
    }

    let (projects, sessions, locators) = builder.finish();
    index.projects = projects;
    index.sessions = sessions;
    index.locators = locators;
    Ok(index)
}

/// 按定位器只读解析单条外部 Agent 会话，转换为墨池原生可渲染的 [`AiConversation`]。
pub fn load_external_session(
    kind: ExternalAgentKind,
    session_id: &str,
    locator: &ExternalSessionLocator,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }

    match locator {
        ExternalSessionLocator::ZCodeDb {
            db_path,
            session_id: raw_id,
            title,
            created_at,
            updated_at,
            ..
        } => parsers_cli::load_zcode_db_session(
            db_path,
            session_id,
            raw_id,
            title,
            *created_at,
            *updated_at,
            cancel,
        ),
        ExternalSessionLocator::CursorStateDb {
            db_path,
            composer_id,
            title,
            updated_at,
        } => parsers_ide::load_cursor_state_db_session(
            db_path,
            session_id,
            composer_id,
            title,
            *updated_at,
            cancel,
        ),
        ExternalSessionLocator::File {
            path,
            title,
            created_at,
            updated_at,
            ..
        } => {
            let mut conv = match kind {
                ExternalAgentKind::Codex => {
                    parsers_cli::load_codex_file(path, session_id, title, cancel)?
                }
                ExternalAgentKind::ClaudeCode => {
                    parsers_cli::load_claude_code_file(path, session_id, title, cancel)?
                }
                ExternalAgentKind::Cursor => {
                    parsers_ide::load_cursor_transcript_file(path, session_id, title, cancel)?
                }
                ExternalAgentKind::Antigravity => {
                    parsers_ide::load_antigravity_file(path, session_id, title, cancel)?
                }
                ExternalAgentKind::GrokBuild => {
                    parsers_cli::load_grok_build_file(path, session_id, title, cancel)?
                }
                ExternalAgentKind::ZCode => {
                    parsers_cli::load_zcode_rollout_file(path, session_id, title, cancel)?
                }
                ExternalAgentKind::DeepseekHarness => {
                    parsers_ide::load_deepseek_harness_file(path, session_id, title, cancel)?
                }
                ExternalAgentKind::KimiCode => {
                    parsers_ide::load_kimi_code_file(path, session_id, title, cancel)?
                }
                ExternalAgentKind::WorkBuddy => {
                    parsers_ide::load_workbuddy_file(path, session_id, title, cancel)?
                }
            };
            if conv.messages.is_empty() {
                if let Ok(fallback) =
                    parsers_ide::load_generic_file(path, session_id, title, cancel)
                {
                    if !fallback.messages.is_empty() {
                        conv = fallback;
                    }
                }
            }
            if conv.created_at <= 0 {
                conv.created_at = *created_at;
            }
            if conv.updated_at <= 0 {
                conv.updated_at = (*updated_at).max(conv.created_at);
            }
            if conv.title.trim().is_empty() {
                conv.title = title.clone();
            }
            Ok(conv)
        }
    }
}

/// 在外部会话正文中快速匹配关键词（大小写不敏感），供侧栏「全部 / 按会话」搜索使用。
pub fn external_session_matches_query(
    kind: ExternalAgentKind,
    session_id: &str,
    locator: &ExternalSessionLocator,
    lower_needle: &str,
    cancel: &AtomicBool,
) -> bool {
    let needle = lower_needle.trim();
    if needle.is_empty() {
        return true;
    }
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    if let Ok(conv) = load_external_session(kind, session_id, locator, cancel) {
        if conv.title.to_lowercase().contains(needle) {
            return true;
        }
        for msg in &conv.messages {
            if msg.content().to_lowercase().contains(needle) {
                return true;
            }
            if let Some(trace) = msg.get("trace").and_then(serde_json::Value::as_array) {
                for step in trace {
                    if step
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|t| t.to_lowercase().contains(needle))
                        || step
                            .get("summary")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|t| t.to_lowercase().contains(needle))
                        || step
                            .get("resultPreview")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|t| t.to_lowercase().contains(needle))
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}
