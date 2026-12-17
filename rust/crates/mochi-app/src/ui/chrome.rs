//! 状态栏属于编辑器列，不横跨整个窗口。绘制和命中共用布局树。

use super::draw::{DrawList, TextStyle};
use super::layout::{Edges, NodeId, NodeKey, Position, Rect, Size, Style, Tree};
use super::settings_values::bounded_number as layout_setting;
use super::theme::{self, Palette};

/// 不可见点击区向相邻面板略微外扩，确保边界处可直接拖拽调宽。
const RESIZE_HIT_WIDTH: f32 = 8.0;

/// C-010 #46：编辑器列至少要剩下这么多；不能为了任何一侧的偏好把它挤没。
pub const MIN_EDITOR_WIDTH: f32 = 300.0;
/// 工作区侧栏允许用户拖到的宽度范围（与既有拖柄一致）。
pub const SIDEBAR_MIN_WIDTH: f32 = 180.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 600.0;
const MIN_DOCKED_INSPECTOR_WIDTH: f32 = 320.0;

/// 一次布局投影得到的有效宽度。用户偏好仍在 [`ChromeState`]，这里只算本次
/// 实际绘制与命中的值；不能拿它回写偏好。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ChromeWidths {
    pub navigation_collapsed: bool,
    pub navigation: f32,
    pub sidebar_visible: bool,
    pub sidebar: f32,
    pub right_sidebar_visible: bool,
    pub right_sidebar: f32,
    pub editor: f32,
    pub agenda_responsive_compact_navigation: bool,
}

/// C-010 #46：所有栏宽的单一预算。普通布局先保编辑器的 300，再按
/// 导航 → 工作区侧栏 → 右栏分配；空间不够时普通布局先退出右栏，再退出
/// 工作区侧栏。停靠议程检查器保留它原来的优先级（先紧凑导航、必要时
/// 隐藏侧栏），不套普通布局的右栏下限。
pub(crate) fn solve_widths(state: &ChromeState, viewport_width: f32) -> ChromeWidths {
    let width = viewport_width.max(0.0);
    if width < MIN_EDITOR_WIDTH {
        return ChromeWidths {
            navigation_collapsed: state.navigation_collapsed,
            navigation: 0.0,
            sidebar_visible: false,
            sidebar: 0.0,
            right_sidebar_visible: false,
            right_sidebar: 0.0,
            editor: width,
            agenda_responsive_compact_navigation: false,
        };
    }

    let layout = configured_layout();
    let tokens = theme::tokens();
    let requested_sidebar = state.sidebar_visible && !state.view.hides_left_panel();
    let requested_right = state.right_sidebar_visible();
    let desired_sidebar = state
        .sidebar_width
        .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
    let desired_right = tokens
        .clamps
        .ai_panel(state.ai_panel_width, width);

    // 旧特例的参数化分支：保留原来的顺序和结果。它可以把检查器压到
    // token 的 ai_panel_min 以下，这是既有行为，不拿来套普通布局的右栏下限。
    if state.agenda_panel_docked && state.right_panel == RightPanel::AgendaInspector {
        let expanded_navigation = tokens.clamps.navigation(state.navigation_width);
        let preferred_sidebar = if requested_sidebar {
            state.sidebar_width
        } else {
            0.0
        };
        let compact = expanded_navigation
            + preferred_sidebar
            + desired_right
            + MIN_EDITOR_WIDTH
            > width;
        let navigation_collapsed = state.navigation_collapsed || compact;
        let navigation = if compact {
            layout.navigation_collapsed_width
        } else {
            state.navigation_effective_width()
        };

        let sidebar_visible = requested_sidebar
            && width - navigation - preferred_sidebar - MIN_EDITOR_WIDTH
                >= MIN_DOCKED_INSPECTOR_WIDTH;
        let sidebar = if sidebar_visible { desired_sidebar } else { 0.0 };
        let available_for_right =
            (width - navigation - sidebar - MIN_EDITOR_WIDTH).max(0.0);
        let right_sidebar = desired_right.min(available_for_right);
        let right_sidebar_visible = requested_right && right_sidebar > 0.0;
        let editor = (width - navigation - sidebar - right_sidebar).max(0.0);
        return ChromeWidths {
            navigation_collapsed,
            navigation,
            sidebar_visible,
            sidebar,
            right_sidebar_visible,
            right_sidebar: if right_sidebar_visible { right_sidebar } else { 0.0 },
            editor,
            agenda_responsive_compact_navigation: compact,
        };
    }

    // 普通布局：硬预算先给编辑器，导航随后；侧栏只有放得下自己的最小宽
    // 才出现，右栏最后分剩余（所以它先于工作区侧栏退出）。
    let navigation_collapsed = state.navigation_collapsed;
    let navigation = state
        .navigation_effective_width()
        .min(width - MIN_EDITOR_WIDTH)
        .max(0.0);
    let sidebar_visible = requested_sidebar
        && width - navigation - MIN_EDITOR_WIDTH >= SIDEBAR_MIN_WIDTH;
    let sidebar = if sidebar_visible {
        desired_sidebar.min(width - navigation - MIN_EDITOR_WIDTH)
    } else {
        0.0
    };
    let right_sidebar_visible = requested_right
        && width - navigation - sidebar - MIN_EDITOR_WIDTH
            >= tokens.clamps.ai_panel_min;
    let right_sidebar = if right_sidebar_visible {
        desired_right.min(width - navigation - sidebar - MIN_EDITOR_WIDTH)
    } else {
        0.0
    };
    let editor = width - navigation - sidebar - right_sidebar;
    ChromeWidths {
        navigation_collapsed,
        navigation,
        sidebar_visible,
        sidebar,
        right_sidebar_visible,
        right_sidebar,
        editor,
        agenda_responsive_compact_navigation: false,
    }
}

/// The same configured shell dimensions feed both layout and native caption geometry.
/// Keep this as a fresh copy so changing a setting affects the next frame immediately.
pub fn configured_layout() -> theme::Layout {
    let mut layout = theme::tokens().layout;
    layout.title_bar_height =
        layout_setting("chrome.titleBarHeight", layout.title_bar_height, 24.0, 64.0);
    layout.title_bar_controls_width = layout_setting(
        "chrome.titleBarControlsWidth",
        layout.title_bar_controls_width,
        90.0,
        240.0,
    );
    layout.status_bar_height = layout_setting(
        "chrome.statusBarHeight",
        layout.status_bar_height,
        12.0,
        48.0,
    );
    layout.tab_bar_height = layout_setting("tabs.height", layout.tab_bar_height, 28.0, 60.0);
    layout.tab_bar_compact_height = layout_setting(
        "tabs.compactHeight",
        layout.tab_bar_compact_height,
        24.0,
        56.0,
    );
    layout.right_sidebar_toolbar_height = layout_setting(
        "chrome.rightSidebarToolbarHeight",
        layout.right_sidebar_toolbar_height,
        32.0,
        72.0,
    );
    layout.resize_handle_width = layout_setting(
        "chrome.resizeHandleWidth",
        layout.resize_handle_width,
        1.0,
        12.0,
    );
    // 高度设置是首选值；放大文字后仍需留出完整的一行，原生标题栏命中也共用此尺寸。
    layout.title_bar_height = layout.title_bar_height.max(TextStyle::Title.line_height());
    layout.status_bar_height = layout
        .status_bar_height
        .max(TextStyle::Caption.line_height());
    layout.tab_bar_height = layout.tab_bar_height.max(TextStyle::Body.line_height());
    layout.tab_bar_compact_height = layout
        .tab_bar_compact_height
        .max(TextStyle::Body.line_height());
    layout
}

fn title_bar_leading_inset() -> f32 {
    layout_setting("chrome.titleBarLeadingInset", 16.0, 0.0, 80.0)
}

fn title_bar_auxiliary_inset() -> f32 {
    layout_setting("chrome.titleBarAuxiliaryInset", 48.0, 0.0, 120.0)
}

fn status_bar_padding_x() -> f32 {
    layout_setting("chrome.statusBarPaddingX", 16.0, 0.0, 64.0)
}

fn toolbar_horizontal_inset() -> f32 {
    layout_setting("chrome.rightToolbarHorizontalInset", 8.0, 0.0, 32.0)
        .max(RESIZE_HIT_WIDTH.max(configured_layout().resize_handle_width))
}

fn toolbar_button_gap() -> f32 {
    layout_setting("chrome.rightToolbarButtonGap", 4.0, 0.0, 20.0)
}

fn toolbar_button_size(toolbar_height: f32) -> f32 {
    layout_setting("chrome.rightToolbarButtonSize", 32.0, 16.0, 48.0).min(toolbar_height.max(0.0))
}

/// 右侧栏当前显示的面板。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanel {
    Outline,
    Assistant,
    AgendaInspector,
    Pomodoro,
    VersionHistory,
    DocumentMounts,
    Annotations,
    Comments,
    AgentInbox,
    /// 桌面卡片：在主窗口里使用与桌面相同的卡片。
    Cards,
    /// 多维表格独立右侧栏大编辑框，与 AI 助手平级。
    BaseCellEditor,
    /// 受控的第三方插件右侧栏容器；具体插件由 App 保存，避免把动态 ID
    /// 混进布局层的 Copy 状态。
    Plugin,
}

impl RightPanel {
    pub fn label_key(self) -> &'static str {
        match self {
            RightPanel::Outline => "ui.chrome.panel.outline",
            RightPanel::Assistant => "ui.chrome.panel.assistant",
            RightPanel::BaseCellEditor => "ui.chrome.panel.base_cell_editor",
            RightPanel::AgendaInspector => "ui.chrome.panel.agenda",
            RightPanel::Pomodoro => "ui.chrome.panel.pomodoro",
            RightPanel::VersionHistory => "ui.chrome.panel.version_history",
            RightPanel::DocumentMounts => "ui.chrome.panel.document_mounts",
            RightPanel::Annotations => "ui.chrome.panel.annotations",
            RightPanel::Comments => "ui.chrome.panel.comments",
            RightPanel::AgentInbox => "ui.chrome.panel.agent_inbox",
            RightPanel::Cards => "ui.chrome.panel.cards",
            RightPanel::Plugin => "ui.chrome.panel.plugin",
        }
    }

    /// Panel display name; toolbar icons are drawn separately.
    pub fn label(self) -> &'static str {
        mochi_i18n::text(self.label_key())
    }
}

/// 主区当前的视图。
///
/// 这不只是"画什么内容"的区别：首页、最近、速记、收件箱这几个独立视图
/// 会把标签栏、状态栏和左侧栏一起藏掉，主区整块交给该视图。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceView {
    /// 编辑器视图：标签栏、正文和状态栏，显示左侧栏。
    Editor,
    /// 首页仪表盘：独占主区。
    Home,
    Recent,
    Templates,
    Marketplace,
    DesktopCards,
    /// 第三方插件的独立工作区；具体插件 ID 由 App 状态持有。
    Plugin,
    /// Agent 定义管理：独立工作区页面，保留其专属的左侧配置导航。
    AgentConfig,
    /// AI 记忆库管理：独立工作区页面，保留其专属的左侧范围导航。
    AiMemory,
    Automations,
    /// 伙伴与日程：左侧栏切换为专属会话或日历侧栏。
    Peers,
    Schedule,
    /// 墨池 AI 工作区：左侧栏换成会话列表（`MochiAISidebar`）。
    MochiAi,
    QuickNote,
    Inbox,
    Graph,
}

impl WorkspaceView {
    /// 独立视图整块接管主区，没有标签栏和状态栏。
    pub fn is_auxiliary_page(self) -> bool {
        matches!(
            self,
            Self::Automations | Self::Marketplace | Self::Templates | Self::DesktopCards
        )
    }

    pub fn is_standalone(self) -> bool {
        self != WorkspaceView::Editor
    }

    /// 判断该视图是否隐藏左侧栏（对应 `showWorkspaceLeftPanel` 的否定条件）。
    /// 日程、墨池 AI 与 Agent 配置视图不在其列，它们会在左侧栏渲染各自的专属面板。
    pub fn hides_left_panel(self) -> bool {
        matches!(
            self,
            WorkspaceView::Home
                | WorkspaceView::Recent
                | WorkspaceView::Templates
                | WorkspaceView::Marketplace
                | WorkspaceView::DesktopCards
                | WorkspaceView::QuickNote
                | WorkspaceView::Inbox
                | WorkspaceView::Automations
                | WorkspaceView::Graph
        )
    }
}

/// Shell 和设置的状态快照，不反向持有服务。
#[derive(Debug, Clone)]
pub struct ChromeState {
    pub dark: bool,
    pub view: WorkspaceView,
    /// 标题栏显示的工作区名；`None` 时只显示"墨池"。
    pub workspace_name: Option<String>,
    pub navigation_width: f32,
    pub navigation_collapsed: bool,
    /// 对应 `showWorkspaceLeftPanel`：首页/最近/速记/收件箱视图下左面板整个不显示。
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    pub ai_panel_open: bool,
    pub ai_panel_width: f32,
    /// 大纲被放到右侧栏时，即使 AI 面板关着右侧栏也要在。
    pub outline_in_ai_sidebar: bool,
    /// 日程检查器被停靠时，右侧栏保持打开。
    pub agenda_panel_docked: bool,
    pub right_panel: RightPanel,
    /// Right-sidebar panel button currently under the pointer.
    pub right_toolbar_hover: Option<RightPanel>,
    /// C-008：没有 macOS 页面、置灰的右栏工具条按钮（不可点、不亮 hover）。
    pub disabled_right_panels: Vec<RightPanel>,
    /// PDF 标注按钮只在当前文件是 PDF 时出现。
    pub active_file_is_pdf: bool,
    /// 多维表格单元格编辑面板只在当前激活文件是 `.mcb` 时出现。
    pub active_file_is_base: bool,
    /// A file is actually visible in the focused main view, not merely retained in the tab strip.
    pub main_file_open: bool,
    /// 有已启用插件贡献右侧栏视图时，右侧栏显示“插件”页签。
    pub plugin_panel_available: bool,
    /// `.mochi/ai-agent/inbox.json`（含外部 `mochi-mcp`）或导出审批队列中的待处理提案数量。
    pub agent_inbox_pending_count: usize,
    pub compact_tab_bar: bool,
    pub status_text: String,
    pub custom_status_bar: bool,
}

impl Default for ChromeState {
    fn default() -> Self {
        let l = configured_layout();
        ChromeState {
            dark: false,
            view: WorkspaceView::Home,
            workspace_name: None,
            navigation_width: l.navigation_width,
            navigation_collapsed: false,
            sidebar_visible: true,
            sidebar_width: l.sidebar_width,
            ai_panel_open: false,
            ai_panel_width: l.ai_panel_width,
            outline_in_ai_sidebar: false,
            agenda_panel_docked: false,
            right_panel: RightPanel::Outline,
            right_toolbar_hover: None,
            disabled_right_panels: Vec::new(),
            active_file_is_pdf: false,
            active_file_is_base: false,
            main_file_open: false,
            plugin_panel_available: false,
            agent_inbox_pending_count: 0,
            compact_tab_bar: false,
            custom_status_bar: false,
            status_text: String::new(),
        }
    }
}

impl ChromeState {
    pub fn right_panel_available(&self, panel: RightPanel) -> bool {
        use mochi_core::official_packs::OfficialPackId;
        let packs = super::settings_values::installed_packs();
        match panel {
            RightPanel::Outline => self.main_file_open && self.outline_in_ai_sidebar,
            RightPanel::Comments => self.main_file_open,
            RightPanel::DocumentMounts => {
                self.main_file_open && packs.supports(OfficialPackId::MochiAi)
            }
            RightPanel::VersionHistory => {
                self.main_file_open
                    && super::settings_values::boolean("git.showVersionHistory", true)
            }
            RightPanel::Annotations => self.main_file_open && self.active_file_is_pdf,
            RightPanel::BaseCellEditor => self.active_file_is_base,
            RightPanel::AgendaInspector => {
                self.view != WorkspaceView::Editor && packs.supports(OfficialPackId::Agenda)
            }
            RightPanel::Cards => {
                self.view != WorkspaceView::Editor && packs.supports(OfficialPackId::DesktopCards)
            }
            RightPanel::Assistant => packs.supports(OfficialPackId::MochiAi),
            RightPanel::Pomodoro => packs.supports(OfficialPackId::Pomodoro),
            RightPanel::Plugin => self.plugin_panel_available,
            RightPanel::AgentInbox => {
                self.view != WorkspaceView::Editor
                    && self.agent_inbox_pending_count > 0
                    && packs.supports(OfficialPackId::MochiAi)
            }
        }
    }

    /// `showRightSidebar = aiPanelOpen || outlineInAISidebar`
    pub fn right_sidebar_visible(&self) -> bool {
        self.ai_panel_open || self.outline_in_ai_sidebar || self.agenda_panel_docked
    }

    fn navigation_effective_width(&self) -> f32 {
        let l = configured_layout();
        if self.navigation_collapsed {
            l.navigation_collapsed_width
        } else {
            theme::tokens().clamps.navigation(self.navigation_width)
        }
    }

    fn tab_bar_height(&self) -> f32 {
        let l = configured_layout();
        if self.compact_tab_bar {
            l.tab_bar_compact_height
        } else {
            l.tab_bar_height
        }
    }
}

/// 搭好的外壳：一棵解算完的控件树 + 各区域的句柄。
pub struct Chrome {
    pub tree: Tree,
    pub title_bar: NodeId,
    pub ai_toggle: NodeId,
    pub theme_toggle: NodeId,
    pub back: NodeId,
    pub notifications_toggle: NodeId,
    pub desktop_toggle: NodeId,
    pub marketplace_toggle: NodeId,
    pub templates_toggle: NodeId,
    pub automations_toggle: NodeId,
    pub new_window_toggle: NodeId,
    pub navigation: NodeId,
    /// 导航栏拖动手柄的布局节点；命中区域与可见宽度分别计算。
    #[allow(dead_code)]
    pub navigation_resize: NodeId,
    pub sidebar: NodeId,
    pub sidebar_resize: NodeId,
    pub editor_column: NodeId,
    pub tab_bar: NodeId,
    pub editor: NodeId,
    pub status_bar: NodeId,
    pub right_sidebar: NodeId,
    #[allow(dead_code)]
    pub right_sidebar_resize: NodeId,
    pub right_sidebar_toolbar: NodeId,
    /// 右侧栏内容区；其可见性参与工具条按钮集合的计算。
    #[allow(dead_code)]
    pub right_sidebar_body: NodeId,
    /// Narrow docked-inspector layout temporarily compacts navigation without
    /// changing the user's persisted navigation preference.
    pub agenda_responsive_compact_navigation: bool,
    /// 三条外侧分隔条的命中测试矩形，加宽且不可见。
    /// 对应的树节点仍保留相同大小的可见矩形。
    navigation_resize_hit: Rect,
    sidebar_resize_hit: Rect,
    right_sidebar_resize_hit: Rect,
}

impl Chrome {
    /// 按状态搭树并解算到 `viewport`。
    pub fn build(state: &ChromeState, viewport: Rect) -> Chrome {
        let l = configured_layout();
        let handle_w = l.resize_handle_width;

        // C-010 #46：绘制、命中和拖柄读同一份有效宽度；偏好不被求解器改写。
        let solved = solve_widths(state, viewport.width());
        let navigation_collapsed = solved.navigation_collapsed;
        let navigation_width = solved.navigation;
        let sidebar_visible = solved.sidebar_visible;
        let sidebar_width = solved.sidebar;
        let right_sidebar_width = solved.right_sidebar;
        let agenda_responsive_compact_navigation =
            solved.agenda_responsive_compact_navigation;

        let mut tree = Tree::new(Style::column());

        // ── 标题栏 ──
        let title_bar = tree.add(
            NodeId::ROOT,
            NodeKey::TitleBar,
            Style::row()
                .h(Size::Fixed(l.title_bar_height))
                .padding(Edges::xy(title_bar_leading_inset(), 0.0)),
        );
        // 让开右侧 138px 的 Windows 窗口控制按钮区
        let ai_toggle = tree.add(
            title_bar,
            NodeKey::TitleBarAiToggle,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(l.title_bar_controls_width),
                    bottom: None,
                }),
        );

        let notifications_toggle = tree.add(
            title_bar,
            NodeKey::TitleBarNotifications,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(l.title_bar_controls_width + l.title_bar_height),
                    bottom: None,
                }),
        );

        let desktop_toggle = tree.add(
            title_bar,
            NodeKey::TitleBarDesktop,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(l.title_bar_controls_width + l.title_bar_height * 2.0),
                    bottom: None,
                }),
        );

        let marketplace_toggle = tree.add(
            title_bar,
            NodeKey::TitleBarMarketplace,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(l.title_bar_controls_width + l.title_bar_height * 3.0),
                    bottom: None,
                }),
        );

        let templates_toggle = tree.add(
            title_bar,
            NodeKey::TitleBarTemplates,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(l.title_bar_controls_width + l.title_bar_height * 4.0),
                    bottom: None,
                }),
        );
        let automations_toggle = tree.add(
            title_bar,
            NodeKey::TitleBarAutomations,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(l.title_bar_controls_width + l.title_bar_height * 5.0),
                    bottom: None,
                }),
        );
        let new_window_toggle = tree.add(
            title_bar,
            NodeKey::TitleBarNewWindow,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(l.title_bar_controls_width + l.title_bar_height * 6.0),
                    bottom: None,
                }),
        );

        let theme_toggle = tree.add(
            title_bar,
            NodeKey::TitleBarThemeToggle,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(l.title_bar_controls_width),
                    bottom: None,
                }),
        );
        let back = tree.add(
            title_bar,
            NodeKey::TitleBarBack,
            Style::row()
                .w(Size::Fixed(l.title_bar_height))
                .h(Size::Fixed(l.title_bar_height))
                .overlay(Position::Overlay {
                    left: Some(8.0),
                    top: Some(0.0),
                    right: None,
                    bottom: None,
                }),
        );
        tree.set_hidden(back, !state.view.is_auxiliary_page());
        let narrow_title = viewport.width() < 520.0;
        let packs = super::settings_values::installed_packs();
        let mut right = l.title_bar_controls_width + l.title_bar_height;
        for (node, key, secondary, pack_allowed) in [
            (
                ai_toggle,
                "navigation.titleBar.assistant",
                false,
                packs.supports(mochi_core::official_packs::OfficialPackId::MochiAi),
            ),
            (
                notifications_toggle,
                "navigation.titleBar.notifications",
                false,
                true,
            ),
            (
                desktop_toggle,
                "navigation.titleBar.desktop",
                true,
                packs.supports(mochi_core::official_packs::OfficialPackId::DesktopCards),
            ),
            (
                marketplace_toggle,
                "navigation.titleBar.marketplace",
                true,
                true,
            ),
            (
                templates_toggle,
                "navigation.titleBar.templates",
                true,
                true,
            ),
            (
                automations_toggle,
                "navigation.titleBar.automations",
                true,
                packs.supports(mochi_core::official_packs::OfficialPackId::Automations),
            ),
            (
                new_window_toggle,
                "navigation.titleBar.newWindow",
                false,
                true,
            ),
        ] {
            let visible = pack_allowed
                && super::settings_values::boolean(key, true)
                && !(narrow_title && secondary);
            tree.set_hidden(node, !visible);
            if visible {
                tree.style_mut(node).position = Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(right),
                    bottom: None,
                };
                right += l.title_bar_height;
            }
        }

        // ── 主体 ──
        let body = tree.add(NodeId::ROOT, NodeKey::None, Style::row());

        let navigation = tree.add(
            body,
            NodeKey::Navigation,
            Style::column().w(Size::Fixed(navigation_width)),
        );
        let navigation_resize = tree.add(
            navigation,
            NodeKey::NavigationResize,
            Style::column()
                .w(Size::Fixed(handle_w))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(0.0),
                    bottom: Some(0.0),
                }),
        );
        // 折叠时没有拖动手柄
        tree.set_hidden(navigation_resize, navigation_collapsed);

        let sidebar = tree.add(
            body,
            NodeKey::Sidebar,
            Style::column().w(Size::Fixed(sidebar_width)),
        );
        // 侧栏的拖动手柄是可见的 4px 灰条，
        // 不像另外两条手柄那样透明
        let sidebar_resize = tree.add(
            sidebar,
            NodeKey::SidebarResize,
            Style::column()
                .w(Size::Fixed(handle_w))
                .overlay(Position::Overlay {
                    left: None,
                    top: Some(0.0),
                    right: Some(0.0),
                    bottom: Some(0.0),
                }),
        );
        // 首页这类独立视图不显示左侧栏；日程/墨池 AI 的左侧栏在，只是内容不同
        tree.set_hidden(sidebar, !sidebar_visible);

        // 编辑器列是唯一的 Grow，min_w 为 0：
        // 窗口拖窄时该被挤扁的是它，不是侧栏。
        let editor_column = tree.add(
            body,
            NodeKey::EditorColumn,
            Style::column().w(Size::Grow(1.0)).min_w(0.0),
        );
        let tab_bar = tree.add(
            editor_column,
            NodeKey::TabBar,
            Style::row().h(Size::Fixed(state.tab_bar_height())),
        );
        let editor = tree.add(
            editor_column,
            NodeKey::Editor,
            Style::column().h(Size::Grow(1.0)),
        );
        // 独立视图整块接管主区：没有标签栏也没有状态栏
        tree.set_hidden(tab_bar, state.view.is_standalone());
        let status_bar = tree.add(
            editor_column,
            NodeKey::StatusBar,
            Style::row()
                .h(Size::Fixed(l.status_bar_height))
                .padding(Edges::xy(status_bar_padding_x(), 0.0)),
        );

        let right_sidebar = tree.add(
            body,
            NodeKey::RightSidebar,
            Style::column().w(Size::Fixed(right_sidebar_width)),
        );
        tree.set_hidden(status_bar, state.view.is_standalone());
        tree.set_hidden(right_sidebar, !solved.right_sidebar_visible);
        let right_sidebar_resize = tree.add(
            right_sidebar,
            NodeKey::RightSidebarResize,
            Style::column()
                .w(Size::Fixed(handle_w))
                .overlay(Position::Overlay {
                    left: Some(0.0),
                    top: Some(0.0),
                    right: None,
                    bottom: Some(0.0),
                }),
        );
        let right_sidebar_toolbar = tree.add(
            right_sidebar,
            NodeKey::RightSidebarToolbar,
            Style::row()
                .h(Size::Fixed(l.right_sidebar_toolbar_height))
                .padding(Edges::xy(toolbar_horizontal_inset(), 0.0))
                .gap(toolbar_button_gap()),
        );
        let right_sidebar_body = tree.add(
            right_sidebar,
            NodeKey::RightSidebarBody,
            Style::column().h(Size::Grow(1.0)),
        );

        tree.layout(viewport);

        // 可见的 4 DIP 分隔条与布局几何保持不变。导航栏和左侧栏手柄向各自所属面板内部加宽；
        // 右侧手柄则跨过编辑器与右侧栏边界加宽，使从编辑器一侧拖向边界时更容易命中手柄。
        let resize_hit_width = RESIZE_HIT_WIDTH.max(handle_w);
        let navigation_resize_hit = if tree.rect(navigation_resize).is_empty() {
            Rect::ZERO
        } else {
            let r = tree.rect(navigation);
            Rect::new(
                (r.right - resize_hit_width).max(r.left),
                r.top,
                r.right,
                r.bottom,
            )
        };
        let sidebar_resize_hit = if tree.rect(sidebar_resize).is_empty() {
            Rect::ZERO
        } else {
            let r = tree.rect(sidebar);
            Rect::new(
                (r.right - resize_hit_width).max(r.left),
                r.top,
                r.right,
                r.bottom,
            )
        };
        let right_sidebar_resize_hit = if tree.rect(right_sidebar_resize).is_empty() {
            Rect::ZERO
        } else {
            let r = tree.rect(right_sidebar);
            Rect::new(
                r.left - resize_hit_width,
                r.top,
                (r.left + resize_hit_width).min(r.right),
                r.bottom,
            )
        };

        Chrome {
            tree,
            title_bar,
            ai_toggle,
            theme_toggle,
            back,
            notifications_toggle,
            desktop_toggle,
            marketplace_toggle,
            templates_toggle,
            automations_toggle,
            new_window_toggle,
            navigation,
            navigation_resize,
            sidebar,
            sidebar_resize,
            editor_column,
            tab_bar,
            editor,
            status_bar,
            right_sidebar,
            right_sidebar_resize,
            right_sidebar_toolbar,
            right_sidebar_body,
            agenda_responsive_compact_navigation,
            navigation_resize_hit,
            sidebar_resize_hit,
            right_sidebar_resize_hit,
        }
    }

    /// 绘制窗口外壳框架（底色、边框、标题栏文字、状态栏文字与右侧栏工具条）；
    /// 各面板的具体内容由对应模块向同一个 `DrawList` 追加。
    pub fn paint(&self, state: &ChromeState, list: &mut DrawList) {
        let p = theme::configured_palette(state.dark);
        let rect = |id: NodeId| self.tree.rect(id);

        // 根底色。窗口被拖大的一瞬间，没被任何面板覆盖的区域会露出来，
        // 不铺底色就会看到上一帧的残留。
        list.rect(self.tree.rect(NodeId::ROOT), p.background);

        // ── 标题栏 ──
        let title = rect(self.title_bar);
        list.rect(title, p.surface);
        list.border_bottom(title, p.border);
        // Keep the product name in the title bar, clipped cleanly before the right-side controls.
        let title_left = title.left
            + if state.view.is_auxiliary_page() {
                title_bar_auxiliary_inset()
            } else {
                title_bar_leading_inset()
            };
        let mut title_right = rect(self.theme_toggle).left;
        for node in [
            self.ai_toggle,
            self.notifications_toggle,
            self.desktop_toggle,
            self.marketplace_toggle,
            self.templates_toggle,
            self.automations_toggle,
            self.new_window_toggle,
        ] {
            if !self.tree.is_hidden(node) {
                title_right = title_right.min(rect(node).left);
            }
        }
        let title_right = (title_right - 8.0).max(title_left);
        let title_rect = Rect::new(title_left, title.top, title_right, title.bottom);
        let app_name = super::text::ellipsize(
            mochi_i18n::text("ui.chrome.app_name"),
            TextStyle::Title,
            title_rect.width(),
        );
        list.text(title_rect, app_name, TextStyle::Title, p.foreground);

        list.icon_centered(
            rect(self.theme_toggle),
            if state.dark {
                super::icons::Icon::SUN
            } else {
                super::icons::Icon::MOON
            },
            18.0,
            p.muted,
        );
        if state.view.is_auxiliary_page() {
            list.icon_centered(
                rect(self.back),
                super::icons::Icon::ARROW_LEFT,
                18.0,
                p.foreground,
            );
        }

        // AI 开关：开启时使用中性选中底色和 accent 前景，关闭时透明 + muted 前景
        if !self.tree.is_hidden(self.ai_toggle) {
            let toggle = rect(self.ai_toggle);
            let assistant_active =
                state.ai_panel_open && state.right_panel == RightPanel::Assistant;
            if assistant_active {
                list.rounded_rect(
                    toggle.inset(Edges::xy(3.0, 3.0)),
                    theme::RADIUS_CONTROL,
                    p.selection_background_on(p.surface),
                );
            }
            list.icon_centered(
                toggle,
                super::icons::Icon::BOT,
                18.0,
                if assistant_active { p.accent } else { p.muted },
            );
        }
        list.icon_centered(
            rect(self.notifications_toggle),
            super::icons::Icon::BELL,
            18.0,
            p.muted,
        );
        if !self.tree.is_hidden(self.new_window_toggle) {
            list.icon_centered(
                rect(self.new_window_toggle),
                super::icons::Icon::APP_WINDOW,
                18.0,
                p.muted,
            );
        }

        for (node, icon, view) in [
            (
                self.automations_toggle,
                super::icons::Icon::GIT_BRANCH,
                WorkspaceView::Automations,
            ),
            (
                self.templates_toggle,
                super::icons::Icon::LAYOUT_GRID,
                WorkspaceView::Templates,
            ),
            (
                self.marketplace_toggle,
                super::icons::Icon::BLOCKS,
                WorkspaceView::Marketplace,
            ),
            (
                self.desktop_toggle,
                super::icons::Icon::MONITOR,
                WorkspaceView::DesktopCards,
            ),
        ] {
            if self.tree.is_hidden(node) {
                continue;
            }
            let r = rect(node);
            let selected = state.view == view;
            if selected {
                list.rounded_rect(r.inset(Edges::xy(4.0, 4.0)), 6.0, p.surface_muted);
            }
            list.icon_centered(r, icon, 18.0, if selected { p.foreground } else { p.muted });
        }

        // ── 导航轨 ──
        let nav = rect(self.navigation);
        list.rect(nav, p.area_navigation_default);
        list.border_right(nav, p.border);

        // ── 侧栏 ──
        if !self.tree.is_hidden(self.sidebar) {
            let side = rect(self.sidebar);
            list.rect(side, p.area_sidebar_default);
            list.border_right(side, p.border);
            // 可见的 4px 拖动手柄（bg-border）
            list.rect(rect(self.sidebar_resize), p.border);
        }

        // ── 编辑器列 ──
        let col = rect(self.editor_column);
        list.rect(col, p.area_main_default);

        if !self.tree.is_hidden(self.tab_bar) {
            // 标签栏底色是 foreground 的 3% 叠在主区底色上（index.css 的 .mochi-tab-bar 规则）
            let tabs = rect(self.tab_bar);
            list.rect(tabs, theme::mix(p.foreground, p.area_main_default, 0.03));
            list.border_bottom(tabs, p.border);
        }

        if !self.tree.is_hidden(self.status_bar) {
            // 状态栏位于列最底部，仅需绘制上边框（border-t）。
            let status = rect(self.status_bar);
            list.hline(status.left, status.right, status.top, p.border);
            if !state.custom_status_bar {
                list.text(
                    status.inset(Edges::xy(status_bar_padding_x(), 0.0)),
                    state.status_text.clone(),
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }

        // ── 右侧栏 ──
        if !self.tree.is_hidden(self.right_sidebar) {
            let panel = rect(self.right_sidebar);
            list.rect(panel, p.area_assistant_default);
            list.border_left(panel, p.border);

            let toolbar = rect(self.right_sidebar_toolbar);
            list.rect(toolbar, p.area_assistant_default);
            list.border_bottom(toolbar, p.border);
            self.paint_toolbar(state, &p, list);
        }
    }

    /// 绘制右侧栏工具条按钮，其可见集合随当前状态动态变化：
    /// 大纲按钮仅在大纲位于右侧栏时显示，PDF 标注按钮仅在当前文件为 PDF 时显示。
    fn paint_toolbar(&self, state: &ChromeState, p: &Palette, list: &mut DrawList) {
        for (panel, r) in self.toolbar_button_rects(state) {
            let button = r.width();
            let active = panel == state.right_panel;
            let disabled = state.disabled_right_panels.contains(&panel);
            let hovered = Some(panel) == state.right_toolbar_hover && !disabled;
            if active && !disabled {
                list.rounded_rect(
                    r,
                    theme::RADIUS_CONTROL,
                    p.selection_background_on(p.area_assistant_default),
                );
            } else if hovered {
                list.rounded_rect(r, theme::RADIUS_CONTROL, p.surface_muted);
            }
            let icon = match panel {
                RightPanel::Outline => super::icons::Icon::LIST,
                RightPanel::Comments => super::icons::Icon::MESSAGE_SQUARE,
                RightPanel::Assistant => super::icons::Icon::SPARKLES,
                RightPanel::BaseCellEditor => super::icons::Icon::EDIT2,
                RightPanel::AgendaInspector => super::icons::Icon::CALENDAR,
                RightPanel::Pomodoro => super::icons::Icon::TIMER,
                RightPanel::DocumentMounts => super::icons::Icon::FILE_TEXT,
                RightPanel::Annotations => super::icons::Icon::PENCIL_LINE,
                RightPanel::VersionHistory => super::icons::Icon::HISTORY,
                RightPanel::AgentInbox => super::icons::Icon::INBOX,
                RightPanel::Cards => super::icons::Icon::LAYOUT_GRID,
                RightPanel::Plugin => super::icons::Icon::PUZZLE,
            };
            list.icon_centered(
                r,
                icon,
                16.0_f32.min(button * 0.55),
                if disabled {
                    theme::mix(p.muted, p.background, 0.55)
                } else if active {
                    p.accent
                } else if hovered {
                    p.foreground
                } else {
                    p.muted
                },
            );
            if panel == RightPanel::AgentInbox && state.agent_inbox_pending_count > 0 {
                let dot = Rect::new(r.right - 8.0, r.top + 3.5, r.right - 2.5, r.top + 9.0);
                list.rounded_rect(dot, 2.75, p.accent);
            }
        }
    }

    /// Contextual toolbar: file tools belong to the visible document only.
    pub fn toolbar_buttons(&self, state: &ChromeState) -> Vec<RightPanel> {
        [
            RightPanel::Outline,
            RightPanel::Comments,
            RightPanel::AgendaInspector,
            RightPanel::Assistant,
            RightPanel::AgentInbox,
            RightPanel::BaseCellEditor,
            RightPanel::Pomodoro,
            RightPanel::Cards,
            RightPanel::DocumentMounts,
            RightPanel::Annotations,
            RightPanel::VersionHistory,
            RightPanel::Plugin,
        ]
        .into_iter()
        .filter(|panel| state.right_panel_available(*panel))
        .collect()
    }

    /// Visible rectangle for one right-sidebar panel button, shared by paint and pointer logic.
    pub fn toolbar_button_rect(&self, state: &ChromeState, panel: RightPanel) -> Option<Rect> {
        self.toolbar_button_rects(state)
            .into_iter()
            .find_map(|(candidate, rect)| (candidate == panel).then_some(rect))
    }

    fn toolbar_button_rects(&self, state: &ChromeState) -> Vec<(RightPanel, Rect)> {
        if self.tree.is_hidden(self.right_sidebar_toolbar) {
            return Vec::new();
        }
        let toolbar = self.tree.rect(self.right_sidebar_toolbar);
        let content = toolbar.inset(Edges::xy(toolbar_horizontal_inset(), 0.0));
        let button = toolbar_button_size(toolbar.height());
        let gap = toolbar_button_gap();
        let top = toolbar.top + (toolbar.height() - button) * 0.5;
        let mut x = content.left;
        let mut rects = Vec::new();
        for panel in self.toolbar_buttons(state) {
            let rect = Rect::from_size(x, top, button, button);
            if rect.right > content.right {
                break;
            }
            rects.push((panel, rect));
            x += button + gap;
        }
        rects
    }

    /// Resolve a toolbar click using the exact rectangles used by `paint_toolbar`.
    pub fn toolbar_button_hit(&self, state: &ChromeState, x: f32, y: f32) -> Option<RightPanel> {
        self.toolbar_button_rects(state)
            .into_iter()
            .find_map(|(panel, rect)| rect.contains(x, y).then_some(panel))
    }

    /// Hit test forwarding.
    pub fn hit(&self, x: f32, y: f32) -> Option<NodeKey> {
        if self.navigation_resize_hit.contains(x, y) {
            return Some(NodeKey::NavigationResize);
        }
        if self.sidebar_resize_hit.contains(x, y) {
            return Some(NodeKey::SidebarResize);
        }
        if self.right_sidebar_resize_hit.contains(x, y) {
            return Some(NodeKey::RightSidebarResize);
        }
        self.tree.hit(x, y).map(|h| h.1)
    }
}

#[cfg(all(test, windows))]
mod tests;
#[cfg(test)]
mod width_tests;
