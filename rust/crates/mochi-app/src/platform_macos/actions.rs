//! C-008：chrome 命中 → 统一动作（纯数据、无副作用）。
//!
//! `ChromeAction` 是「可点元素 → 动作」的唯一分类结果；真正改状态只在
//! `Runtime::apply_chrome_action` 里。分类函数是纯的，测试可以直接遍历 hit 枚举。

use crate::ui::chrome::RightPanel;
use crate::ui::command::CommandAction;
use crate::ui::home::Action as HomeAction;
use crate::ui::layout::NodeKey;
use crate::ui::navigation::{NavHit, NavItem};
use crate::ui::sidebar::SidebarHit;
use crate::ui::tab_bar;
use crate::ui::welcome::WelcomeHit;

/// 统一动作：指针命中后得到的纯数据。`Resize` 带着起拖的抓取偏移。
#[derive(Debug, Clone, PartialEq)]
pub enum ChromeAction {
    Welcome(WelcomeHit),
    Nav(NavHit),
    Sidebar(SidebarHit),
    Tab(tab_bar::Hit),
    NewTab,
    Home(HomeAction),
    Toolbar(RightPanel),
    Resize { key: NodeKey, grab_offset: f32 },
}

/// 没有页面的导航项 → 置灰（不可点）。
pub fn nav_item_disabled(item: NavItem) -> bool {
    matches!(
        item,
        NavItem::MochiAi
            | NavItem::QuickNote
            | NavItem::Peers
            | NavItem::AgentConfig
            | NavItem::Automations
    )
}

/// 画成灰的 nav 项（paint 用；与 `nav_item_disabled` 同源）。
pub const DISABLED_NAV_ITEMS: &[NavItem] = &[
    NavItem::MochiAi,
    NavItem::QuickNote,
    NavItem::Peers,
    NavItem::AgentConfig,
    NavItem::Automations,
];

/// nav 的 hit 是否禁用（`None` = 没画 / 不可能产生）。
pub fn nav_hit_disabled(hit: &NavHit) -> bool {
    match hit {
        NavHit::Item(item) => nav_item_disabled(*item),
        NavHit::TypeAdd(_) => true,
        NavHit::PluginEntry(_) => true,
        NavHit::NewLibraryField => true,
        _ => false,
    }
}

/// `WelcomeHit` 全部接了动作（Welcome 没有 disabled）。
pub fn welcome_action(hit: WelcomeHit) -> Option<ChromeAction> {
    Some(ChromeAction::Welcome(hit))
}

/// `NavHit` → 动作；`None` = 置灰 / 不接。
pub fn nav_action(hit: NavHit) -> Option<ChromeAction> {
    if nav_hit_disabled(&hit) {
        return None;
    }
    Some(ChromeAction::Nav(hit))
}

/// `SidebarHit`：不画的（Back / Editor）不接；其余都有动作。
pub fn sidebar_action(hit: SidebarHit) -> Option<ChromeAction> {
    match hit {
        SidebarHit::Back | SidebarHit::Editor => None,
        _ => Some(ChromeAction::Sidebar(hit)),
    }
}

/// tab bar 的 `Hit`：`Unpin` 永远不产生（pinned=false）→ 不接。
pub fn tab_action(hit: tab_bar::Hit) -> Option<ChromeAction> {
    match hit {
        tab_bar::Hit::Unpin(_) => None,
        _ => Some(ChromeAction::Tab(hit)),
    }
}

/// 右栏工具条：只有 Outline 有页面；其余没有页面 → 置灰。
pub fn right_panel_disabled(panel: RightPanel) -> bool {
    panel != RightPanel::Outline
}

pub fn right_panel_hit(panel: RightPanel) -> Option<ChromeAction> {
    if right_panel_disabled(panel) {
        None
    } else {
        Some(ChromeAction::Toolbar(panel))
    }
}

/// Home 的 `Action` 中「没有页面 / 做不了」的 → 置灰（不可点）。
pub fn home_action_disabled(action: &HomeAction) -> bool {
    matches!(
        action,
        HomeAction::OpenAi
            | HomeAction::OpenAiSession(_)
            | HomeAction::OpenMarketplace
            | HomeAction::OpenPomodoro
            | HomeAction::OpenScheduleItem(_)
            | HomeAction::ToggleScheduleItem(_)
            | HomeAction::OpenAutomations
            | HomeAction::OpenDesktopCards
    )
}

pub fn home_action(action: HomeAction) -> Option<ChromeAction> {
    if home_action_disabled(&action) {
        None
    } else {
        Some(ChromeAction::Home(action))
    }
}

/// 命令面板里 macOS 上真能执行的命令（其它置灰、回车不执行）。
pub fn command_action_enabled(action: CommandAction) -> bool {
    matches!(
        action,
        CommandAction::NewFile
            | CommandAction::ToggleTheme
            | CommandAction::GoHome
            | CommandAction::GoSchedule
            | CommandAction::GoInbox
            | CommandAction::GoGraph
            | CommandAction::GoTemplates
            | CommandAction::Settings
    )
}

/// 画成灰的右栏工具条按钮（paint 用）：除 Outline 之外都没有 macOS 页面。
pub const DISABLED_RIGHT_PANELS: &[RightPanel] = &[
    RightPanel::Assistant,
    RightPanel::AgendaInspector,
    RightPanel::Pomodoro,
    RightPanel::VersionHistory,
    RightPanel::DocumentMounts,
    RightPanel::Annotations,
    RightPanel::Comments,
    RightPanel::AgentInbox,
    RightPanel::Cards,
    RightPanel::BaseCellEditor,
    RightPanel::Plugin,
];

/// C-008：Welcome 的 `RefreshAgents`。照 Windows `detect_local_cli_agents` 的语义
/// （PATH 上 / 家目录下有没有这些 CLI 的痕迹）。
pub fn detect_local_cli_agents() -> Vec<crate::ui::welcome::DetectedAgent> {
    use crate::ui::welcome::DetectedAgent;
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let has_home_dir = |folder: &str| home.as_ref().is_some_and(|h| h.join(folder).exists());
    let command_on_path = |name: &str| {
        std::env::var_os("PATH")
            .map(|path| {
                std::env::split_paths(&path).any(|dir| {
                    let candidate = dir.join(name);
                    candidate.is_file()
                })
            })
            .unwrap_or(false)
    };
    vec![
        DetectedAgent {
            id: "claude",
            label: "Claude Code",
            installed: command_on_path("claude") || has_home_dir(".claude"),
        },
        DetectedAgent {
            id: "codex",
            label: "Codex CLI",
            installed: command_on_path("codex") || has_home_dir(".codex"),
        },
        DetectedAgent {
            id: "cursor",
            label: "Cursor",
            installed: command_on_path("cursor") || has_home_dir(".cursor"),
        },
        DetectedAgent {
            id: "gemini",
            label: "Gemini CLI",
            installed: command_on_path("gemini") || has_home_dir(".gemini"),
        },
    ]
}
