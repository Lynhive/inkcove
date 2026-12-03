//! 应用顶层门面：集中声明业务子模块并将字符、按键与 IME 输入统一路由至焦点作用域。

mod accessibility;
mod agenda_compatibility;
#[cfg(test)]
mod agenda_document_tests;
mod agenda_documents;
mod agenda_efficiency;
mod agenda_locate;
mod agenda_mode;
mod agenda_page;
mod agenda_panel;
mod agenda_reports;
mod agenda_review;
mod agenda_tick;
mod agent_configuration;
mod ai_auto_attach;
mod ai_composer_popup;
mod ai_context;
mod ai_controls;
mod ai_conversations;
mod ai_edit_approvals;
mod ai_execution;
mod ai_float;
mod ai_follow_up;
mod ai_images;
mod ai_interactions;
mod ai_locator;
mod ai_memory_page;
mod ai_messages;
mod ai_panel_actions;
#[cfg(test)]
mod ai_rich_reply_tests;
mod ai_scroll;
mod ai_search;
mod ai_sessions;
mod ai_surfaces;
mod ai_temporary_documents;
mod ai_titles;
mod ai_voice;
#[cfg(test)]
mod assistant_menu_tests;
mod assistant_menus;
mod base;
mod base_automation;
mod base_export;
#[cfg(test)]
mod base_pointer_tests;
mod canvas_editor;
mod capture_hub;
mod clipboard_edit;
mod cloud_sync_settings;
mod code_scroll;
#[cfg(test)]
mod code_scroll_tests;
mod code_title_editor;
mod codex_controls;
mod color_picker;
mod command_palette;
mod commands;
mod console_agent;
mod context_menus;
mod creation_dialogs;
mod desktop_cards;
mod dialog_dispatch;
mod doc_lens;
mod document_blocks;
mod document_chunks;
mod document_drop;
mod document_embeds;
mod document_mode;
mod document_outline;
mod document_scripts;
mod document_unread;
mod edit_keys;
mod editor_ai;
mod editor_blocks;
mod editor_comments;
mod editor_craft;
mod editor_find;
mod editor_formatting;
mod editor_image_controls;
mod editor_lifecycle;
mod editor_pointer;
mod exam_editor;
mod exporting;
mod external_agent_logs;
mod external_drop;
mod favorites;
mod file_approvals;
#[cfg(test)]
mod file_event_tests;
mod file_jobs;
mod folder_base;
mod font_picker;
mod frame;
mod global_import;
mod home_dashboard;
mod image_ocr;
mod inbox_page;
mod inline_diff;
mod input_focus;
mod input_scopes;
mod interactive_page;
mod keyboard_shortcuts;
#[cfg(test)]
mod library_appearance_tests;
mod link_navigation;
mod link_preview;
mod linked_base;
mod local_agent_settings;
mod main_content;
mod mapped_folder_dialog;
pub(crate) mod marketplace;
mod math_editor;
mod memory;
mod menu_dispatch;
mod menu_hover;
#[cfg(test)]
mod menu_routing_tests;
mod mindmap_editor;
mod multi_window;
mod native_surfaces;
mod navigation_actions;
mod navigation_drag;
#[cfg(test)]
mod navigation_preference_tests;
mod navigation_preferences;
mod notifications;
mod object_links;
mod object_picker_host;
mod official_packs;
mod outline_colors;
mod overlays;
#[cfg(test)]
mod pane_outline_tests;
mod pdf_editor;
mod peers;
mod peers_actions;
mod peers_menu;
#[cfg(debug_assertions)]
mod platform_snapshot;
mod plugin_extensions;
mod plugin_manage;
mod plugin_pages;
mod plugin_runtime;
#[cfg(test)]
mod plugin_runtime_tests;
mod plugin_settings;
mod plugin_view_input;
mod pointer_click;
mod pointer_cursor;
mod pointer_feedback;
mod pointer_motion;
mod pointer_wheel;
mod properties_editor;
mod provider_settings;
#[cfg(test)]
mod provider_tests;
mod quick_navigation;
mod quick_open;
mod recovery_history;
pub(crate) mod remote_image_cache;
mod remote_images;
mod resource_usage;
pub(crate) mod retrieval_engine;
mod right_panel;
mod right_panel_actions;
mod right_panel_context;
#[cfg(test)]
mod right_panel_context_tests;
mod save_conflicts;
mod script_security;
mod scrollbars;
mod settings_actions;
mod settings_numbers;
mod settings_overlay;
#[cfg(test)]
mod settings_overlay_tests;
mod settings_state;
mod share_card;
#[cfg(test)]
mod shared_settings_tests;
mod sidebar_chrome;
mod sidebar_interactions;
#[cfg(test)]
mod sidebar_navigation_tests;
mod slash_menu;
mod split;
mod state;
mod status;
mod tab_routing;
mod table_cell_editor;
mod table_menus;
mod template_pages;
mod text_input;
mod timers;
mod title;
mod toast_feedback;
mod tree_preferences;
mod updates;
#[cfg(test)]
mod ux_tests;
mod viewer_interactions;
mod welcome_onboarding;
mod wiki_suggestions;
#[cfg(test)]
mod window_focus_tests;
mod window_lifecycle;
mod window_motion;
mod workflows;
mod workspace_graph;
mod workspace_lifecycle;
mod workspace_search;

use input_scopes::{ScopeKind, TextTarget};
pub use state::CaptionAction;
use state::{
    deleted_versions_key, launch_installer_after_exit, pending_edits_from_transcript, shift_down,
    update_notes_for_dialog, uuid_v4, AgentConfigState, AgentSourceEditor, AiFloat, AiFloatDrag,
    AiMemoryState, AiState, CreatingLibrary, DialogAction, Drag, DragTarget, Focus, MenuAction,
    NavState, PanelsState, ScheduleState, SearchJob, SettingsState, SidebarState, SidebarTreeDrag,
    SidebarTreeDrop, SidebarTreeDropKind, TextSaveActivity, ToolbarMenu, ViewsState,
    WorkspaceIndexEvent, MAPPED_FOLDER_HOLD_MS, SETTINGS_LAST_SECTION_KEY, SETTINGS_LAST_TAB_KEY,
    SETTINGS_SCROLL_KEY, SIDEBAR_MAX, SIDEBAR_MIN, TREE_DRAG_THRESHOLD,
};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

use mochi_core::ai::agent_inbox::AgentInboxService;
use mochi_core::ai::document_mounts::AiDocumentMountService;
use mochi_core::ai::models::AiMessage;
use mochi_core::ai::permission::AiPermissionService;
use mochi_core::ai::session::{
    self as ai_session, AiConversation, AiSessionMeta, AiSessionService, AiStoredMessage,
};
use mochi_core::ai::tools::host::ActiveDocument;
use mochi_core::analytics::HomeAnalytics;
use mochi_core::app_settings::{self, AppSettings, SettingValue, SettingValueType};
use mochi_core::capture::CaptureService;
use mochi_core::mochi_url::{self, build_mochi_resource_url, ResourceKind};
use mochi_core::search::{SearchQueryResult, SearchService};
use mochi_core::settings::SettingsService;
use mochi_core::sidecars;
use windows::core::{Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, IsZoomed, PostMessageW};

use crate::ai_runtime::{self, AppHost, HostSnapshot, RunEvent, RunHandle};
use crate::gfx::{self, Renderer};
use crate::platform;
use crate::shell::{NavigationDirection, Shell, TabKind, TreeDropPosition};
use crate::ui::agenda;
use crate::ui::agent_config;
use crate::ui::ai_workspace;
use crate::ui::assistant;
use crate::ui::base_view;
use crate::ui::canvas_view;
use crate::ui::chrome::{Chrome, ChromeState, RightPanel, WorkspaceView};
use crate::ui::code_blocks;
use crate::ui::command::{self, CommandAction};
use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::exam_view;
use crate::ui::findbar;
use crate::ui::format::{self, Format};
use crate::ui::icons::Icon;
use crate::ui::layout::{NodeKey, Rect};
use crate::ui::mapped_folder;
use crate::ui::navigation::{self, NavHit, NavItem, NavLayout, NavModel};
use crate::ui::panels::{comments, inbox, mounts, pomodoro, version};
use crate::ui::pdf_annotations;
use crate::ui::providers;
use crate::ui::search::{self, RowKind, SearchHit, SearchLayout, SearchState};
use crate::ui::settings::{
    self, ContentLayout as SettingsContentLayout, EditingField, NavLayout as SettingsNavLayout,
};
use crate::ui::sheet_view;
use crate::ui::sidebar::{
    self, EditKind, Editing, SidebarHit, SidebarLayout, SidebarModel, TreeDropIndicator,
};
use crate::ui::table_edit;
use crate::ui::theme::Palette;
use crate::ui::toolbar;
use crate::ui::viewer;
use crate::ui::views;
use crate::ui::widgets::{
    ButtonKind, Dialog, DialogButton, DialogField, DialogHit, FieldKey, FieldLook, Menu, MenuItem,
    TextField,
};
use crate::ui::{backlinks, outline, tab_bar, theme};
use crate::view::{DocPane, HomePane, MainContent, SourcePane, TabFacts};

pub struct App {
    overlays: overlays::State,
    updates: updates::State,
    console_jobs: console_agent::SystemState,
    web_clipper: Arc<mochi_core::web_clipper::Receiver>,
    deferred_workspace: Option<workspace_lifecycle::DeferredWorkspace>,
    desktop: desktop_cards::State,
    marketplace: marketplace::State,
    workflows: workflows::State,
    notifications: notifications::State,
    automation: base_automation::State,
    base_export: base_export::State,
    object_picker_cache: object_picker_host::Cache,
    desktop_source_cache: object_picker_host::Cache,
    open_document_count: usize,
    tabs: tab_routing::TabStrip,
    file_icons: HashMap<PathBuf, String>,
    capture: Option<crate::capture_window::Handle>,
    editor_ai: editor_ai::State,
    inline_diff: Option<crate::ui::inline_diff::Session>,
    workspace_graph: crate::ui::workspace_graph::State,
    linked_base: linked_base::State,
    split: split::State,
    file_jobs: crate::file_runtime::Jobs,
    remote_images: remote_images::State,
    ai_requests: std::collections::VecDeque<std::time::Instant>,
    renderer: Renderer,
    shell: Shell,
    settings: Arc<SettingsService>,
    settings_revision: u64,
    /// 按描述表读写设置。与 `settings` 共享同一个存储。
    app_settings: AppSettings,
    prefs: SettingsState,
    /// 设置 → 云同步页面状态与后台同步线程。
    cloud: cloud_sync_settings::CloudUi,
    plugins: plugin_runtime::PluginRuntime,
    window_motion: window_motion::State,
    link_preview: link_preview::State,
    panels: PanelsState,
    peers: peers::State,
    sched: ScheduleState,
    agent: AgentConfigState,
    memory_page: AiMemoryState,
    views: ViewsState,
    quick_nav: quick_navigation::QuickNavRuntime,
    ai: AiState,
    ai_surfaces: ai_surfaces::State,
    external_agents: external_agent_logs::State,
    state: ChromeState,
    page_history: Vec<WorkspaceView>,
    /// 复用同一个指令列表，避免每帧重新分配。
    list: DrawList,

    nav: NavState,
    /// 上一帧的导航轨布局。点击要与绘制用同一份，否则「画在这儿、点在那儿」。
    nav_layout: NavLayout,
    backlinks: right_panel::Backlinks,
    outline: document_outline::State,
    chunk_bar_hover: Option<crate::ui::large_document::Action>,
    scrollbars: scrollbars::State,
    focus: Focus,
    input_feedback: crate::ui::input_feedback::CaretFeedback,
    input_scopes: input_scopes::InputState,
    side: SidebarState,
    pending_ai_delete: Option<mochi_core::ai::message_ops::Deletion>,
    search_job: SearchJob,
    workspace_index_generation: u64,
    workspace_index_rx: Option<Receiver<(u64, WorkspaceIndexEvent)>>,
    quick_open: quick_open::Catalog,
    /// 文件查看器上一帧的排布与悬停。
    viewer_layout: viewer::Layout,
    viewer_hover: Option<viewer::Hit>,
    pdf_text_pending: Option<(PathBuf, sidecars::PdfAnnotation)>,
    pdf_jobs: HashMap<PathBuf, (crate::pdf::PdfHandle, Receiver<crate::pdf::PdfEvent>)>,
    /// 搜索历史。关闭搜索覆盖层后仍保留。
    search_history: Vec<String>,

    home: HomePane,
    doc: DocPane,
    table_editing: Option<table_edit::Editing>,
    /// 插入空白行后，下一帧排版完成时开始编辑这个源码位置所在的单元格。
    pending_table_cell: Option<usize>,
    block_pointer: Option<(f32, f32)>,
    chunk_edge_until: Option<std::time::Instant>,
    editor_pointer: editor_pointer::State,
    comment_bubbles: Vec<(Rect, String)>,
    comment_ranges: editor_comments::Cache,
    wiki_suggestions: wiki_suggestions::State,
    source: SourcePane,
    /// 接收后台线程计算的首页统计快照。
    home_rx: Option<Receiver<HomeAnalytics>>,
    home_dirty: bool,

    /// 上一帧布局计算得到的侧栏内容区域，用于滚动边界限制。
    tree_area: Rect,
    /// 上一帧布局计算得到的编辑器内容区域，用于滚轮事件与滚动边界限制。
    editor_area: Rect,
    document_stream: console_agent::streaming::State,
    document_scripts: document_scripts::State,
    doc_lenses: doc_lens::Registry,
    image_ocr: image_ocr::State,
    /// 上一帧的工具栏区域（仅在编辑文件时非空）。
    toolbar_area: Rect,
    /// 文档内查找条（Ctrl+F / Ctrl+H）。
    find: Option<findbar::State>,
    find_layout: findbar::Layout,
    /// 表格查找的匹配（表、记录、字段下标），与查找条计数器对齐。
    base_find_hits: Vec<(usize, usize, usize)>,
    /// 全局 Alt+Left 快捷键使用的文件级导航栈。
    toolbar_hover: Option<toolbar::Hit>,
    toolbar_menu: Option<ToolbarMenu>,
    /// 标记用户是否已显式进入编辑器（点击或输入）。
    /// `Focus::Main` 为默认焦点，不能直接作为编辑态判断依据，避免刚打开文件时即展开首块源码或显示光标。
    editor_engaged: bool,
    autosave: editor_lifecycle::Autosave,

    /// 首帧是否已经按 DPI 调整过窗口大小。见 `platform::scale_window_to_dpi`。
    initial_sized: bool,
    /// 窗口句柄的裸值。后台线程要往 UI 线程投消息时用它重建 `HWND`。
    /// 在 `WM_CREATE` 时记录，此前为 0。
    hwnd_raw: isize,
    interactive_pages: Vec<crate::ui::interactive::State>,
    interactive_window_visible: Option<bool>,
    interactive_due: Option<std::time::Instant>,
    interactive_reclaim_due: Option<std::time::Instant>,
    last_window_title: String,
    drag: Option<Drag>,
    /// 本次点击命中了哪个窗口按钮，在窗口过程里消费。
    caption_action: Option<CaptionAction>,
    /// 指针是否悬在某个窗口按钮上。悬停高亮是这三个按钮唯一的可发现性来源。
    caption_hover: Option<usize>,
    status_bar: status::State,
    toast_feedback: toast_feedback::State,
    commands: commands::State,
    high_surrogate: Option<(u16, input_scopes::InputOwner)>,
    title_editing: Option<title::Editing>,
    code_title_editing: Option<code_title_editor::Editing>,
    math_editing: Option<math_editor::Editing>,
    craft: editor_craft::State,
    background: Option<(String, (u32, u32))>,
    suppress_alt_char: bool,
    welcome: welcome_onboarding::State,
    accessibility: platform::accessibility::AccessibilityBridge,
    // Fields drop in declaration order: keep the apartment until every interface drops.
    _com: mochi_platform::com::ComGuard,
    _runtime: Arc<mochi_platform::com::WinRtRuntime>,
}

impl App {
    pub(crate) fn with_settings(settings: Arc<SettingsService>) -> Result<Self> {
        let com = mochi_platform::com::ComGuard::current_or_sta()?;
        #[cfg(test)]
        crate::test_support::keep_winrt_runtime();
        let runtime = mochi_platform::com::WinRtRuntime::shared()?;
        crate::ui::editor_preferences::set(Default::default());
        crate::ui::settings_values::reset();
        mochi_i18n::set_locale(&AppSettings::new(Arc::clone(&settings)).language());
        crate::ui::shortcuts::load(None);
        let search_history: Vec<String> = settings
            .get("search.history")
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let app = Self {
            overlays: overlays::State::default(),
            updates: updates::State::default(),
            console_jobs: Default::default(),
            web_clipper: Arc::new(mochi_core::web_clipper::Receiver::new(Arc::clone(
                &settings,
            ))),
            deferred_workspace: None,
            desktop: desktop_cards::State::default(),
            marketplace: marketplace::State::default(),
            notifications: notifications::State::new(&settings),
            workflows: workflows::State::default(),
            automation: base_automation::State::default(),
            base_export: base_export::State::default(),
            object_picker_cache: object_picker_host::Cache::default(),
            desktop_source_cache: object_picker_host::Cache::default(),
            open_document_count: 0,
            tabs: Default::default(),
            file_icons: HashMap::new(),
            capture: None,
            editor_ai: editor_ai::State::default(),
            inline_diff: None,
            workspace_graph: crate::ui::workspace_graph::State::default(),
            linked_base: linked_base::State::default(),
            split: split::State::default(),
            file_jobs: crate::file_runtime::Jobs::default(),
            remote_images: remote_images::State::default(),
            ai_requests: Default::default(),
            renderer: Renderer::new()?,
            shell: Shell::new(),
            app_settings: AppSettings::new(Arc::clone(&settings)),
            prefs: SettingsState::default(),
            cloud: Default::default(),
            plugins: Default::default(),
            window_motion: Default::default(),
            link_preview: Default::default(),
            panels: PanelsState::default(),
            peers: peers::State::default(),
            sched: ScheduleState::default(),
            agent: AgentConfigState::default(),
            memory_page: AiMemoryState::default(),
            views: ViewsState::default(),
            quick_nav: quick_navigation::QuickNavRuntime::default(),
            ai: AiState::default(),
            ai_surfaces: ai_surfaces::State::default(),
            external_agents: external_agent_logs::State::default(),
            settings_revision: settings.revision(),
            settings,
            page_history: Vec::new(),
            state: ChromeState {
                custom_status_bar: true,
                ..ChromeState::default()
            },
            list: DrawList::new(),
            nav: NavState::default(),
            nav_layout: NavLayout::default(),
            backlinks: Default::default(),
            outline: Default::default(),
            chunk_bar_hover: None,
            scrollbars: scrollbars::State::default(),
            focus: Focus::Main,
            input_scopes: input_scopes::InputState::default(),
            input_feedback: crate::ui::input_feedback::CaretFeedback::default(),
            side: SidebarState::default(),
            pending_ai_delete: None,
            search_job: SearchJob {
                generation: 0,
                rx: None,
                cancel: None,
                timer_pending: false,
            },
            workspace_index_generation: 0,
            workspace_index_rx: None,
            quick_open: quick_open::Catalog::default(),
            viewer_layout: viewer::Layout::default(),
            viewer_hover: None,
            pdf_text_pending: None,
            pdf_jobs: HashMap::new(),
            search_history,
            home: HomePane::default(),
            doc: DocPane::default(),
            table_editing: None,
            pending_table_cell: None,
            block_pointer: None,
            chunk_edge_until: None,
            editor_pointer: editor_pointer::State::default(),
            comment_bubbles: Vec::new(),
            comment_ranges: Default::default(),
            wiki_suggestions: wiki_suggestions::State::default(),
            source: SourcePane::default(),
            home_rx: None,
            home_dirty: true,
            tree_area: Rect::ZERO,
            editor_area: Rect::ZERO,
            document_stream: Default::default(),
            document_scripts: Default::default(),
            doc_lenses: Default::default(),
            image_ocr: Default::default(),
            toolbar_area: Rect::ZERO,
            find: None,
            find_layout: findbar::Layout::default(),
            base_find_hits: Vec::new(),
            toolbar_hover: None,
            toolbar_menu: None,
            editor_engaged: false,
            autosave: Default::default(),
            initial_sized: false,
            hwnd_raw: 0,
            interactive_pages: Vec::new(),
            interactive_window_visible: None,
            interactive_due: None,
            interactive_reclaim_due: None,
            last_window_title: String::new(),
            drag: None,
            caption_action: None,
            caption_hover: None,
            status_bar: Default::default(),
            toast_feedback: Default::default(),
            commands: Default::default(),
            high_surrogate: None,
            title_editing: None,
            code_title_editing: None,
            math_editing: None,
            craft: Default::default(),
            background: None,
            suppress_alt_char: false,
            welcome: Default::default(),
            accessibility: platform::accessibility::AccessibilityBridge::new(),
            _com: com,
            _runtime: runtime,
        };
        crate::ui::settings_values::set_installed_packs(app.installed_packs());
        Ok(app)
    }
}

#[cfg(test)]
mod tests;
