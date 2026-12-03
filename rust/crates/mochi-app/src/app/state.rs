//! 定义应用共享状态、拖动状态及侧边栏树拖放数据。
use super::*;

/// 一次进行中的面板宽度拖动。
///
/// 记录指针与面板边缘的相对偏移：从手柄中间按下拖动时，
/// 可避免面板宽度先跳变以对齐指针。
#[derive(Debug, Clone, Copy)]
pub(super) struct Drag {
    pub(super) target: DragTarget,
    /// 按下时指针相对面板边缘的偏移（DIP）。
    pub(super) grab_offset: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DragTarget {
    EditorImage,
    /// 图片正文按下后先等待阈值，再将完整图片块移动到插入线处。
    EditorImageMove,
    /// 块左侧 `⋮⋮` 手柄按下后拖拽移动整块或标题折叠子树。
    EditorBlockMove,
    /// 编辑器左右边距拖拽多块直角框选。
    EditorBlockMarquee,
    EditorTable,
    EditorCode,
    EditorProgress,
    EditorTableColumn,
    Split,
    TabBarDrag,
    WorkspaceTab,
    TablePickerSelect,
    Navigation,
    Sidebar,
    SettingsNav,
    SettingsContent,
    AiPanel,
    /// 按住左键在编辑器里拖动：扩展选区。
    EditorSelect,
    TableCellSelect,
    BaseCellSelect,
    BaseDetailBodySelect,
    BaseGridSelect,
    MindMapNodeSelect,
    MindMapNodeDrag,
    CodeTitleSelect,
    MathSelect,
    ProviderFieldSelect,
    SettingsFieldSelect,
    SettingsSlider(usize),
    AiTextSelect,
    AiInputSelect,
    ObjectPickerQuery,
    DialogFieldSelect,
    DialogFieldScrollbar,
    DialogNoteScrollbar,
    /// 图片查看器里拖动平移。
    ViewerPan,
    CanvasCard,
    CanvasPan,
    PdfAnnotation,
    /// 文件树按下后等待越过阈值；松开时仍保留普通单击行为。
    SidebarTree,
    /// 日程时间轴里拖动时间块改期 / 改时长。
    ScheduleBlock,
    /// 全局知识图谱画布拖拽平移、框选与生长时间轴拖动。
    WorkspaceGraphPan,
    WorkspaceGraphMarquee,
    WorkspaceGraphTimeline,
}

pub(super) const TREE_DRAG_THRESHOLD: f32 = 8.0;
pub(super) const MAPPED_FOLDER_HOLD_MS: u32 = 350;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarTreeDropKind {
    Before,
    After,
    Into,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SidebarTreeDrop {
    pub(super) path: PathBuf,
    pub(super) kind: SidebarTreeDropKind,
}

#[derive(Debug, Clone)]
pub(super) struct SidebarTreeDrag {
    pub(super) source_path: PathBuf,
    pub(super) source_is_dir: bool,
    pub(super) source_is_mapped_folder: bool,
    pub(super) workspace_root: PathBuf,
    pub(super) start_x: f32,
    pub(super) start_y: f32,
    pub(super) pointer_x: f32,
    pub(super) pointer_y: f32,
    pub(super) pressed_at: std::time::Instant,
    pub(super) active: bool,
    pub(super) drop: Option<SidebarTreeDrop>,
}

/// 侧栏宽度的拖动范围（180..600）。
pub(super) const SIDEBAR_MIN: f32 = 180.0;

pub(super) const SIDEBAR_MAX: f32 = 600.0;

// 设置覆盖层的最近位置属于应用设置，关闭窗口后跨进程启动也能恢复。
pub(super) const SETTINGS_LAST_TAB_KEY: &str = "settings.lastTab";

pub(super) const SETTINGS_LAST_SECTION_KEY: &str = "settings.lastSection";

pub(super) const SETTINGS_SCROLL_KEY: &str = "settings.scroll";

/// 点击时 Shift 是否按着（Shift+点击 = 扩展选区）。鼠标消息里没有这一位，只能问键盘状态。
pub(super) fn shift_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
    // SAFETY: GetKeyState 仅读取当前线程消息队列的虚拟键状态，无内存安全前提。
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

/// 从工具回执中提取挂到会话消息上的局部编辑提案，格式与旧版会话一致。
///
/// 工具回执本身仍作为隐藏消息保存；这里仅识别稳定的
/// `data.pendingEdit`（以及 headless host 使用的 `pendingEdit`）形状，
/// 不把任意工具输出当成可执行文件操作。
pub(super) fn pending_edits_from_transcript(transcript: &[AiMessage]) -> Vec<serde_json::Value> {
    transcript
        .iter()
        .filter(|message| message.role == "tool")
        .filter_map(|message| message.content.as_deref())
        .filter_map(|content| serde_json::from_str::<serde_json::Value>(content).ok())
        .filter_map(|value| {
            value
                .get("data")
                .and_then(|data| data.get("pendingEdit"))
                .or_else(|| value.get("pendingEdit"))
                .filter(|edit| edit.is_object())
                .cloned()
        })
        .collect()
}

/// 文件树右键菜单里的动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MenuAction {
    PeerMenu(peers_menu::PeerMenuCmd),
    AgendaAttachDocument(PathBuf),
    AiSession(String, ai_sessions::SessionAction),
    AiPrompt(Option<String>),
    ToggleFavorite(PathBuf),
    AiMessage(String, String, assistant::MessageAction),
    MountAiMessage(String, String, PathBuf),
    PickAiMessageDocuments(String, String),
    SelectAgent(String),
    SetAgentFollowUpFrequency(mochi_core::ai::FollowUpFrequency),
    OpenAgentDefinitions,
    MountAiSession(PathBuf),
    PickAiMountDocument,
    LibraryScope(Option<usize>, String),
    EnterTreeFolder(PathBuf),
    LeaveTreeFolder,
    HideNavigation(NavItem),
    SetLibraryHidden(String, bool),
    ManageHiddenLibraries,
    /// 插件 `menus` 贡献的命令：`(命令 id, JSON 编码的参数)`。
    PluginCommand(String, String),
    /// 插件 `showQuickPick` 的选项：`(对话框编号, 选项序号)`。
    PluginPick(u64, usize),
    /// 插件视图下拉选择的选项序号。
    PluginSelect(usize),
    /// 设置页插件「管理」菜单：`(插件 id, 操作)`；操作为空表示说明行。
    PluginManage(String, String),
    SetTreeModuleIcons(String, bool),
    TreeColorMenu(PathBuf, crate::ui::tree_preferences::ColorTarget),
    SetTreeColor(
        PathBuf,
        crate::ui::tree_preferences::ColorTarget,
        Option<u32>,
    ),
    TreeBackgroundScope(PathBuf),
    ToggleTreeBackgroundScope(PathBuf, bool),
    SetScriptTrust(PathBuf, bool),
    ScriptSecuritySettings,
    HideTitleBarEntry(&'static str),
    CloseTabs(usize, &'static str),
    ExportDocument(PathBuf, String),
    FileIcon(PathBuf),
    SetFileIcon(PathBuf, Option<String>),
    SortFiles,
    SetSort(String),
    ImportFiles(PathBuf),
    ExportFile(PathBuf),
    SaveAsTemplate(PathBuf),
    NewSubdocument(PathBuf),
    Properties(PathBuf),
    AiPermission(PathBuf),
    SetAiPermission(PathBuf, String),
    FileToAssistant(PathBuf),
    BaseCellToAssistant(PathBuf, base_view::AiCellContext),
    BaseCellInsert(usize, usize, base_view::InsertDirection),
    MindMapNode(super::mindmap_editor::MindMapMenuAction),
    SelectionAi(String, bool),
    SelectionToAssistant,
    SplitRight(PathBuf),
    WorkspaceSplit(crate::workspace_layout::SplitDirection),
    WorkspaceAi,
    WorkspaceClose,
    WorkspaceNext,
    WorkspaceMoveTab,
    PinTab(usize),
    CloseTab(usize),
    NewWindow(Option<PathBuf>, bool),
    MoveTabToNewWindow(usize),
    MoveTabToWindowMenu(usize),
    MoveTabToWindow(usize, isize),
    MoveActiveTabToNewWindow,
    MoveActiveTabToWindowMenu,
    SwitchWindowMenu,
    ActivateWindow(isize),
    NewLink(PathBuf),
    NewBase(PathBuf),
    OpenFolderAsBase(PathBuf),
    NewCanvas(PathBuf),
    NewMindMap(PathBuf),
    AgendaPick(agenda::panel::PickSlot, Option<String>),
    AgendaColor(Option<String>),
    CodeLanguage(usize, String),
    InsertScriptButton,
    NewFile(PathBuf),
    /// 打开快速打开面板（Ctrl+P）。
    OpenQuickOpen,
    NewFolder(PathBuf),
    NewMappedFolder(PathBuf),
    DuplicateFile(PathBuf),
    RenamePath(PathBuf),
    DeletePath(PathBuf),
    Refresh,
    RefreshTab(PathBuf),
    Rename(usize),
    Delete(usize),
    CopyPath(PathBuf),
    CopyRelativePath(PathBuf),
    CopyMochiUrl(PathBuf, bool),
    ObjectPresentation(usize, bool),
    CopyObjectLink(String),
    InsertObject,
    ShowInExplorer(PathBuf),
    ShowInFileTree(PathBuf),
    OpenTab(PathBuf),
    /// 设置页下拉：把第 `0` 项描述符设成 `1`。
    SetEnum(usize, String),
    /// 设置页字体选择器：把第 `0` 项字体描述符设成系统已安装字体 `1`（空串表示跟随默认/界面字体）。
    SetFontFamily(usize, String),
    /// 收件箱：归档目标库。
    PickInboxLibrary(usize),
    /// 工具栏下拉（段落格式 / 插入）选中的格式化操作。
    Format(Format),
    /// 窄工具栏的“更多”菜单复用原有工具栏动作。
    ToolbarAction(crate::ui::toolbar::Hit),
    /// 顶栏「三个点」菜单切换文档三视图（文稿 / 导图 / 演示）。
    SelectDocLens(crate::ui::doc_lens::DocLens),
    /// 窄栏演示模式下收纳进「三个点」菜单的演示控制动作。
    DeckAction(crate::ui::doc_lens::DeckHit),
    /// 服务方设置中的模型选择器；服务方 ID 可防止表单切换到其他服务方后，
    /// 迟到的结果被错误采用。
    SelectProviderModel(String, String),
    /// 服务方设置中的协议选择器；服务方 ID 可防止表单切换或关闭后，
    /// 菜单项仍被触发。
    SelectProviderProtocol(String, String),
    SelectProviderPreset(String, Option<usize>),
    /// 聊天设置中切换当前全局 AI 提供商。
    SelectChatProvider(String),
    /// 独立 AI 工作区左上角切换「墨池 AI / 外部本地 Agent 日志」。
    SelectAiWorkspaceAgentSource(Option<mochi_core::ai::external_logs::ExternalAgentKind>),
    RefreshExternalAgentLogs,
    OpenExternalAgentLogSettings,
    AddCodexProvider,
    AddCliProvider(String),
    OpenCodexProviderSettings,
    /// Codex 订阅的动态模型、速度和推理力度菜单。
    OpenCodexModelMenu,
    OpenCodexServiceTierMenu,
    OpenCodexReasoningMenu,
    RefreshCodexCatalog,
    CancelCodexProbe,
    SelectCodexModel(String),
    SelectCodexServiceTier(String),
    SelectCodexReasoningEffort(String),
    WorkflowProvider(String, Option<String>),
    WorkflowReference(String, String, String),
    WorkflowAction(crate::ui::workflows::Hit),
    InsertMath,
    InsertMermaid,
    InsertHtmlDemo,
    SlashAi(super::slash_menu::SlashAiKind),
    PropertyPresetAdd(String),
    PropertySetStatus(String, String),
    PropertyBeginEdit(crate::ui::properties_header::EditTarget),
    PropertyCustomNew,
    ToggleHeadingFold(usize),
    Container(usize, crate::ui::containers::Action),
    Table(usize, table_edit::Action),
    TableRowsMenu(usize),
    /// 在单元格所在行的上方（false）或下方（true）插入空白行，并开始编辑新行。
    TableBlankRow(usize, bool),
    TableColumnsMenu(usize),
    TableParagraphMenu(usize),
    TableBorders(usize),
    ImageWidth(usize),
    PreviewEditorImage(usize),
    CopyEditorImage(usize),
    CommentSelection,
    QuoteSelectionToCanvas,
    BlockParagraphMenu,
    BlockFormatMenu,
    BlockAiMenu,
    BlockAlign(Align),
    BlockIndent(bool),
    BlockColorMenu(bool),
    Block(usize, super::editor_blocks::BlockEdit),
    OutlineColor {
        heading: usize,
        color: Option<u32>,
    },
    EditorCopy,
    EditorCut,
    EditorPaste,
    EditorPastePlain,
    EditorSelectAll,
    TextColor(bool, u32),
    ClearTextColor(bool),
    SetColorSetting(usize, String),
    PickSystemColor(Box<MenuAction>, Option<u32>),
}

/// 工具栏上打开着的下拉。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolbarMenu {
    Heading,
    Insert,
    Color(bool),
    Align,
    Indent,
    More,
}

/// 模态对话框的动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DialogAction {
    UninstallPlugin {
        workspace: PathBuf,
        id: String,
    },
    /// 插件 `showInputBox` / `showConfirm` 的回答。
    PluginPrompt {
        ticket: u64,
        accept: bool,
    },
    DocumentDrop {
        request: Box<document_drop::Request>,
        action: document_drop::Action,
    },
    AgendaReportOpen {
        path: PathBuf,
    },
    AgendaReportRegenerate {
        period: mochi_core::agenda::reports::ReportPeriod,
        date: chrono::NaiveDate,
    },
    DesktopFiles {
        card: String,
        page: String,
        command: crate::desktop_window::folder::Command,
        paths: Vec<String>,
        move_files: bool,
    },
    ImportPackage {
        workspace: PathBuf,
        package: Box<mochi_core::transfer::Package>,
        remaining: Vec<PathBuf>,
    },
    RememberFolderDrop,
    ImportDropped {
        paths: Vec<PathBuf>,
        target: PathBuf,
        mapping: bool,
    },
    WorkflowApprove {
        id: String,
        revision: i64,
        enable: bool,
        run: bool,
    },
    WorkflowDiscard,
    WorkflowDiscardEditor,
    WorkflowDelete {
        id: String,
        revision: i64,
    },
    /// 快捷导航的原生表单入口，内容保存在与插件兼容的 data.json。
    QuickNavAddItem,
    CreateLink(PathBuf),
    QuickNavAddGroup,
    QuickNavEditItem(String),
    QuickNavRenameGroup(String),
    QuickNavDeleteGroup(String),
    QuickNavSetBrowser,
    RestoreBlockDocument(PathBuf, String),
    RenameFile(PathBuf),
    RenameAiSession(String),
    NewAiSessionProject(String),
    SaveAiPrompt(Option<String>),
    ClearAiSession(String),
    ReplaceAiDraft {
        session_id: String,
        text: String,
    },
    /// 首次在墨池 AI 页面切换外部本地 Agent 日志查看前请求用户授权。
    AuthorizeExternalAgentLogs(mochi_core::ai::external_logs::ExternalAgentKind),
    DeleteAiRound,
    ConflictReload(PathBuf),
    ConflictOverwrite(PathBuf),
    ConflictCopy(PathBuf),
    SetShortcut(&'static str),
    EnableAutomaticAiEdits,
    FileIcon(PathBuf),
    CreateSubdocument(PathBuf),
    CreateTemplate(String),
    CreateTemplateGroup,
    ExamText {
        path: PathBuf,
        block: usize,
        question: Option<usize>,
        note: bool,
    },
    CreateBase(PathBuf),
    CreateBaseFromTemplate {
        parent: PathBuf,
        template_id: String,
    },
    AutomationText(base_automation::TextEdit),
    BaseEdit {
        path: PathBuf,
        edit: base_view::Edit,
        original: String,
    },
    DeleteProvider(String),
    DeleteAiSession(String),
    ScriptButtonSave {
        path: PathBuf,
        start: usize,
        original: String,
    },
    ScriptButtonDelete {
        path: PathBuf,
        start: usize,
        original: String,
    },
    EmbedHtmlSave {
        path: PathBuf,
        range: (usize, usize),
        original: String,
    },
    ScriptButtonApprove,
    ScriptButtonCancel,
    ScriptButtonWait,
    ScriptButtonContinue,
    ScriptSecuritySettings,
    ContainerTitle {
        path: PathBuf,
        start: usize,
        original: String,
    },
    PickEditorImage,
    ImageWidth {
        path: PathBuf,
        start: usize,
        original: String,
        identity: u64,
        revision: u64,
    },
    InsertEditorLink {
        image: bool,
        path: PathBuf,
        range: (usize, usize),
        original: String,
        label: String,
    },
    EditEditorMath {
        path: PathBuf,
        range: (usize, usize),
        original: String,
        display: bool,
    },
    DownloadAppUpdate,
    SkipAppUpdate,
    DismissAppUpdate,
    Dismiss,
    /// 新建文件/文件夹对话框（空白处右键用的是对话框，目录上右键用内联编辑）。
    CreateInDialog {
        parent: PathBuf,
        folder: bool,
    },
    DeleteToTrash(PathBuf),
    DeletePermanently(PathBuf),
    /// 版本历史：把文件恢复到某次提交（先自动创建恢复前快照，`restore_file` 里做）。
    RestoreVersion {
        path: PathBuf,
        oid: String,
    },
    RestoreRecoverySnapshot {
        path: PathBuf,
        id: i64,
    },
    RestoreTimeMachineEntry {
        path: PathBuf,
        locator: mochi_core::time_machine::EntryLocator,
    },
    /// 日程：删除一条任务/日程。
    ReviewScheduleDiff {
        raw: serde_json::Value,
        approve: bool,
    },
    ReviewConsoleAction {
        raw: serde_json::Value,
        approve: bool,
    },
    PdfText,
    PdfPage,
}

/// 「删除的版本」只是隐藏，记在设置里，键为小写路径。
pub(super) fn deleted_versions_key(path: &std::path::Path) -> String {
    format!(
        "mochi:deleted-versions:{}",
        mochi_core::paths::forward_slash_path(path).to_lowercase()
    )
}

pub(super) fn update_notes_for_dialog(notes: &str) -> String {
    let notes = notes.trim().replace("\r\n", "\n");
    if notes.is_empty() {
        mochi_i18n::text("app.updates.no_release_notes").into()
    } else {
        notes
    }
}

/// 启动独立于应用进程的更新助手。它只接收已通过 SHA-256 校验的本地安装包路径，
/// 等待本进程退出后才执行安装，因此不会尝试覆盖仍被 Windows 锁定的 exe。
pub(super) fn launch_installer_after_exit(installer: &Path) -> std::result::Result<(), String> {
    mochi_core::distribution::require_standalone_updater()?;
    if !installer.is_file() {
        return Err(mochi_i18n::text("app.updates.package_missing").into());
    }
    let helper = installer.with_file_name(format!(
        "apply-update-{}-{}.ps1",
        std::process::id(),
        mochi_core::jstime::now_millis()
    ));
    let script = r#"
param(
  [Parameter(Mandatory = $true)][int]$TargetPid,
  [Parameter(Mandatory = $true)][string]$InstallerPath
)
try {
  while (Get-Process -Id $TargetPid -ErrorAction SilentlyContinue) {
    Start-Sleep -Milliseconds 200
  }
  $ErrorActionPreference = 'Stop'
  $log = $InstallerPath + '.install.log'
  $installArgs = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/INKCOVERESTART=1', ('/LOG="' + $log + '"'))
  $process = Start-Process -FilePath $InstallerPath -ArgumentList $installArgs -WindowStyle Hidden -Wait -PassThru
  if ($process.ExitCode -ne 0) {
    throw "Inkcove installer failed ($($process.ExitCode)); see $log"
  }
}
catch {
  $_ | Out-String | Set-Content -LiteralPath ($InstallerPath + '.error.txt') -Encoding UTF8
  Add-Type -AssemblyName System.Windows.Forms
    [System.Windows.Forms.MessageBox]::Show($_.ToString(), 'Inkcove update failed') | Out-Null
}
finally {
  Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}
"#
    .replace(
        "Inkcove installer failed",
        mochi_i18n::text("app.updates.installer_failed"),
    )
    .replace(
        "'Inkcove update failed'",
        &format!("'{}'", mochi_i18n::text("app.updates.installer_failed_title")),
    );
    std::fs::write(&helper, script).map_err(|error| {
        mochi_i18n::message(
            "app.updates.helper_create_failed",
            &[("error", error.to_string())],
        )
    })?;
    use mochi_platform::process::hidden_command;

    match hidden_command("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&helper)
        .arg("-TargetPid")
        .arg(std::process::id().to_string())
        .arg("-InstallerPath")
        .arg(installer)
        .spawn()
    {
        Ok(_) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&helper);
            Err(error.to_string())
        }
    }
}

/// 根据时间戳和进程 ID 初始化伪随机状态，生成带 UUID v4 版本位和变体位的评论 ID。
pub(super) fn uuid_v4() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut x = nanos as u64 ^ 0x9E37_79B9_7F4A_7C15 ^ (std::process::id() as u64).rotate_left(32);
    let mut next = || {
        // xorshift64*
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let a = next();
    let b = next();
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        (a & 0xFFF) as u16,
        ((b >> 48) as u16 & 0x3FFF) | 0x8000,
        b & 0xFFFF_FFFF_FFFF
    )
}

/// 点击标题栏按钮后通知窗口执行的操作。由窗口过程统一调用 `ShowWindow`，
/// `App` 仅负责向外传递该意图。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionAction {
    Minimize,
    ToggleMaximize,
    Close,
}

/// 键盘输入此刻送到哪。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Focus {
    CanvasText,
    Workflow,
    DocumentTitle,
    PropertyChip,
    CodeTitle,
    Math,
    /// 主区（源码编辑面）。
    Main,
    /// 导航轨里的新建库输入框。
    NavNewLibrary,
    /// 侧栏顶部的搜索框。
    SidebarSearch,
    /// 侧栏里的内联编辑框（新建/重命名）。
    SidebarEditor,
    /// 模态对话框（它的输入框，或只是拦截 Esc/Enter）。
    Dialog,
    /// 全局搜索覆盖层的输入框。
    Search,
    SettingsField,
    SettingsSearch,
    /// 版本历史面板的提交信息框。
    VersionMessage,
    /// 评论面板的撰写框。
    CommentCompose,
    /// AI 助手的输入框。
    AiInput,
    /// AI 记忆库整页的搜索、标题与正文编辑框。
    AiMemoryQuery,
    AiMemoryTitle,
    AiMemoryEdit,
    AiMessageQuery,
    AiSessionQuery,
    ProviderField,
    /// 设置 → 云同步页面的输入框。
    CloudSyncField,
    /// 插件视图里的输入框。
    PluginField,
    TableCell,
    BaseCell,
    BaseDetailBody,
    MindMapNode,
    /// 日程的快速添加框 / 搜索框。
    ScheduleQuick,
    ScheduleQuery,
    ScheduleForm,
    /// 收件箱里正在编辑的条目或顶部速记框。
    InboxQuick,
    InboxEdit,
    /// 官方资源市场的顶部搜索框。
    MarketplaceQuery,
    /// 最近视图的搜索框。
    RecentQuery,
    /// 文档查找条的查找框。
    FindQuery,
    /// 文档查找条的替换框。
    FindReplacement,
    /// 命令面板 / 快速打开的输入框。
    Command,
    /// AI 定义独享视图中的源码编辑器。
    AgentSource,
    /// 伙伴（Peers）聊天输入框、侧栏搜索框与角色配置输入框。
    PeerInput,
    PeerSearch,
    PeerConfigField(usize),
}

/// 拖动悬浮窗：移动记指针相对左上角的偏移，缩放记指针相对右下角的偏移。
#[derive(Debug, Clone, Copy)]
pub(super) enum AiFloatDrag {
    Move { dx: f32, dy: f32 },
    Resize { right: f32, bottom: f32 },
}

/// 墨池窗口内的 AI 助手悬浮窗。内容和右侧栏是同一份面板，只是画在一块更小的区域里。
#[derive(Debug, Clone, Copy)]
pub(super) struct AiFloat {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) drag: Option<AiFloatDrag>,
}

impl AiFloat {
    pub(super) fn rect(self) -> Rect {
        Rect::from_size(self.x, self.y, self.w, self.h)
    }

    pub(super) fn clamp_into(&mut self, view: Rect) {
        let min_w = 320.0_f32.min(view.width().max(1.0));
        let min_h = 420.0_f32.min(view.height().max(1.0));
        self.w = self.w.clamp(min_w, view.width().max(min_w));
        self.h = self.h.clamp(min_h, view.height().max(min_h));
        self.x = self
            .x
            .clamp(view.left, (view.right - self.w).max(view.left));
        self.y = self.y.clamp(view.top, (view.bottom - self.h).max(view.top));
    }
}

/// AI 助手的运行期状态（面板状态在 `assistant::State`）。
#[derive(Default)]
pub(super) struct AiState {
    pub(super) pending_memory: Option<crate::memory_runtime::Exchange>,
    pub(super) memory_jobs: Vec<crate::memory_runtime::Job>,
    pub(super) follow_up_jobs: Vec<crate::follow_up_runtime::FollowUpJob>,
    pub(super) title_jobs: Vec<super::ai_titles::Job>,
    pub(super) export_requests: Option<Arc<crate::export_requests::Queue>>,
    pub(super) workspace: ai_workspace::State,
    pub(super) workspace_side: ai_workspace::Layout,
    pub(super) panel: assistant::State,
    pub(super) layout: assistant::Layout,
    /// 窗口内悬浮的 AI 助手。打开时右侧栏收起，内容和侧栏是同一份。
    pub(super) float: Option<AiFloat>,
    pub(super) run: Option<RunHandle>,
    pub(super) run_wake: Option<Arc<ai_runtime::RunWake>>,
    pub(super) stream_frame_dirty: bool,
    pub(super) stream_frame_timer_armed: bool,
    pub(super) last_stream_paint_at: Option<std::time::Instant>,
    pub(super) animation_timer_armed: bool,
    /// 后台线程共享的宿主快照。
    pub(super) snapshot: Arc<Mutex<HostSnapshot>>,
    pub(super) host: Option<Arc<AppHost>>,
    /// 权限服务与 `host` 共享同一份；单独留一个句柄给将来的「AI 权限设置」面板用。
    #[allow(dead_code)]
    pub(super) permissions: Option<Arc<AiPermissionService>>,
    /// 本机录音、转写与显式模型下载的后台任务。
    pub(super) voice: super::ai_voice::State,
}

/// 一次即将落盘的文本文件保存，用于把保存前后的字数写入活动日志。
#[derive(Debug, Clone)]
pub(super) struct TextSaveActivity {
    pub(super) path: PathBuf,
    pub(super) before_words: usize,
    pub(super) after_words: usize,
}

/// Agent 配置页的状态与上一帧布局。
#[derive(Default)]
pub(super) struct AgentConfigState {
    pub(super) updates: Vec<mochi_core::ai::agent_config::updates::AgentUpdate>,
    pub(super) update_review: Option<mochi_core::ai::agent_config::updates::AgentUpdate>,
    pub(super) update_diff: String,
    pub(super) update_upstream: bool,
    pub(super) update_banner: Rect,
    pub(super) mcp_rx: Option<Receiver<(String, std::result::Result<usize, String>)>>,
    pub(super) data: agent_config::Data,
    pub(super) loaded: bool,
    pub(super) error: Option<String>,
    pub(super) scroll: f32,
    pub(super) hover: Option<agent_config::Hit>,
    pub(super) layout: agent_config::Layout,
    pub(super) nav_layout: agent_config::NavLayout,
    pub(super) nav_scroll: f32,
    pub(super) nav_hover: Option<agent_config::NavHit>,
    // Agent 配置分区独立于文档标签页。
    pub(super) section: usize,
    pub(super) source_editor: Option<AgentSourceEditor>,
    pub(super) source_drafts: HashMap<PathBuf, AgentSourceEditor>,
}

pub(super) struct AgentSourceEditor {
    pub(super) path: PathBuf,
    pub(super) field: TextField,
    pub(super) area: Rect,
    pub(super) dirty: bool,
}

/// AI 记忆库独立整页视图的状态与上一帧布局。
pub(super) struct AiMemoryState {
    pub(super) loaded: bool,
    pub(super) return_view: WorkspaceView,
    pub(super) scope: usize,
    pub(super) query: TextField,
    pub(super) counts: [usize; 4],
    pub(super) items: Vec<crate::ui::ai_memory::MemoryPageItem>,
    pub(super) active_context_hint: String,
    pub(super) editor: Option<crate::ui::ai_memory::MemoryEditor>,
    pub(super) scroll: f32,
    pub(super) hover: Option<crate::ui::ai_memory::Hit>,
    pub(super) layout: crate::ui::ai_memory::Layout,
    pub(super) nav_layout: crate::ui::ai_memory::NavLayout,
    pub(super) nav_scroll: f32,
    pub(super) nav_hover: Option<crate::ui::ai_memory::NavHit>,
}

impl Default for AiMemoryState {
    fn default() -> Self {
        Self {
            loaded: false,
            return_view: WorkspaceView::MochiAi,
            scope: 0,
            query: TextField::new("搜索记忆标题、内容或标签…"),
            counts: [0; 4],
            items: Vec::new(),
            active_context_hint: String::new(),
            editor: None,
            scroll: 0.0,
            hover: None,
            layout: Default::default(),
            nav_layout: Default::default(),
            nav_scroll: 0.0,
            nav_hover: None,
        }
    }
}

/// 日程待办页的状态与上一帧布局（主区 + 左侧栏）。
#[derive(Default)]
pub(super) struct ScheduleState {
    pub(super) reports: agenda_reports::State,
    pub(super) timer_armed: bool,
    pub(super) reminder_workspace: Option<PathBuf>,
    pub(super) reminder_cursor: Option<chrono::NaiveDateTime>,
    pub(super) delivered: HashSet<String>,
    /// 数据属于哪个工作区；换工作区时清空撤销栈和视图状态。
    pub(super) workspace: Option<PathBuf>,
    /// 上次读取时的文件指纹，用来发现别处的修改。
    pub(super) stamp: Option<mochi_core::agenda::store::Stamp>,
    /// 用户修改产生的精确变更集；Ctrl+Z / Ctrl+Y 在两个栈之间移动。
    pub(super) undo: Vec<mochi_core::agenda::ChangeSet>,
    pub(super) redo: Vec<mochi_core::agenda::ChangeSet>,
    pub(super) view: agenda::State,
    pub(super) layout: agenda::Layout,
    pub(super) inspector_layout: agenda::Layout,
    pub(super) side_layout: agenda::side::SideLayout,
}

/// 收件箱 / 最近 两个独立视图的状态与上一帧布局。
#[derive(Default)]
pub(super) struct ViewsState {
    pub(super) favorites: views::favorites::State,
    pub(super) inbox: views::inbox::State,
    pub(super) inbox_layout: views::inbox::Layout,
    #[allow(clippy::type_complexity)]
    pub(super) inbox_triage_rx: Option<
        Receiver<(
            u64,
            std::result::Result<Vec<mochi_core::capture::triage::TriageSuggestion>, String>,
        )>,
    >,
    pub(super) inbox_triage_generation: u64,
    pub(super) inbox_triage_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(super) recent: views::recent::State,
    pub(super) recent_layout: views::recent::Layout,
    pub(super) templates: crate::ui::templates::State,
    pub(super) templates_layout: crate::ui::templates::Layout,
}

/// 右侧栏五个数据面板的状态与上一帧布局。
#[derive(Default)]
pub(super) struct PanelsState {
    pub(super) agenda_document_cache: agenda_documents::BacklinkCache,
    pub(super) agenda_backlinks: Vec<(Rect, crate::ui::agenda::document_chips::Hit)>,
    pub(super) agenda_backlink_scroll: f32,
    pub(super) agenda_backlink_max_scroll: f32,
    pub(super) agenda_backlink_area: Rect,
    pub(super) recovery_timer_armed: bool,
    pub(super) annotation_scroll: f32,
    pub(super) annotation_layout: pdf_annotations::Layout,
    pub(super) version: version::State,
    pub(super) version_layout: version::Layout,
    pub(super) version_rx: Option<Receiver<version::LoadResult>>,
    pub(super) pomodoro: pomodoro::State,
    pub(super) pomodoro_layout: Vec<(Rect, pomodoro::Hit)>,
    pub(super) comments: comments::State,
    pub(super) comments_layout: comments::Layout,
    pub(super) mounts: mounts::State,
    pub(super) mounts_layout: mounts::Layout,
    pub(super) inbox: inbox::State,
    pub(super) inbox_layout: inbox::Layout,
    pub(super) agent_inbox_workspace: Option<PathBuf>,
    pub(super) agent_inbox_stamp: Option<(Option<std::time::SystemTime>, u64)>,
    pub(super) agent_inbox_last_probe: Option<std::time::Instant>,
    pub(super) agent_inbox_seen_mcp_ids: std::collections::HashSet<String>,
    pub(super) today_scroll: f32,
    pub(super) today_layout: crate::ui::today_schedule::TodayLayout,
    /// 番茄钟计时器是否已在跑（避免重复 SetTimer）。
    pub(super) pomodoro_timer_armed: bool,
}

pub(super) struct SettingsState {
    pub(super) providers: providers::State,
    pub(super) provider_layout: providers::Layout,
    pub(super) codex: super::codex_controls::State,
    pub(super) local_agents: super::local_agent_settings::State,
    /// 连接测试结果附带代数编号。后续点击所对应的状态优先，
    /// 并会忽略过期工作线程的结果。
    pub(super) provider_rx: Option<Receiver<(u64, super::provider_settings::ProviderTestResult)>>,
    pub(super) provider_generation: u64,
    pub(super) provider_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// 模型选择器要使用服务方真实返回的 `/models` 数据。
    #[allow(clippy::type_complexity)]
    pub(super) provider_models_rx: Option<
        Receiver<(
            u64,
            String,
            String,
            std::result::Result<Vec<String>, String>,
        )>,
    >,
    pub(super) provider_models_generation: u64,
    pub(super) provider_models_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(super) scroll: f32,
    pub(super) search: TextField,
    pub(super) editing: Option<EditingField>,
    pub(super) nav_layout: SettingsNavLayout,
    pub(super) nav_scroll: f32,
    /// 「个性化」分区列表是否展开；切换页面时保持，直到用户手动收起。
    pub(super) customization_expanded: bool,
    /// 上一次绘制导航时的页面，用于在进入「个性化」时自动展开。
    pub(super) nav_painted_tab: String,
    pub(super) content_layout: SettingsContentLayout,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            providers: providers::State::default(),
            provider_layout: providers::Layout::default(),
            codex: super::codex_controls::State::default(),
            local_agents: super::local_agent_settings::State::default(),
            provider_rx: None,
            provider_generation: 0,
            provider_cancel: None,
            provider_models_rx: None,
            provider_models_generation: 0,
            provider_models_cancel: None,
            scroll: 0.0,
            search: TextField::localized("app.settings.search_placeholder"),
            editing: None,
            nav_layout: SettingsNavLayout::default(),
            nav_scroll: 0.0,
            customization_expanded: false,
            nav_painted_tab: String::new(),
            content_layout: SettingsContentLayout::default(),
        }
    }
}

/// 后台搜索状态：每次请求附带单调递增的代号，用于丢弃晚到的旧结果，
/// 防止快速输入时先前的慢查询覆盖最新结果。
pub(super) struct SearchJob {
    pub(super) generation: u64,
    pub(super) rx: Option<Receiver<(u64, SearchQueryResult)>>,
    pub(super) cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// 查询词变了、等去抖计时器到点再搜。
    pub(super) timer_pending: bool,
}

impl SearchJob {
    pub(super) fn invalidate(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.generation = self.generation.wrapping_add(1);
        self.rx = None;
    }
}

impl Drop for SearchJob {
    fn drop(&mut self) {
        self.invalidate();
    }
}

/// 打开工作区后的全量搜索索引。任务只持有索引服务，结果以 generation 标记，
/// 用户快速切换工作区时旧任务的 UI 消息不会污染新工作区。
pub(super) enum WorkspaceIndexEvent {
    Progress(mochi_core::metadata_index::FullIndexProgress),
    Finished(std::result::Result<usize, String>),
}

/// Direct child counts arrive in background results after the tree has painted.
#[derive(Default)]
pub(super) struct SidebarFolderCounts {
    root: Option<PathBuf>,
    tree_revision: Option<u64>,
    generation: u64,
    request_tx: Option<std::sync::mpsc::Sender<(u64, PathBuf)>>,
    #[allow(clippy::type_complexity)]
    result_rx:
        Option<std::sync::mpsc::Receiver<(u64, u64, PathBuf, std::result::Result<usize, String>)>>,
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    current_revision: Option<Arc<std::sync::atomic::AtomicU64>>,
    requested: HashSet<PathBuf>,
    pending: HashSet<PathBuf>,
    values: HashMap<PathBuf, usize>,
}

impl SidebarFolderCounts {
    pub(super) fn values(&self) -> &HashMap<PathBuf, usize> {
        &self.values
    }

    pub(super) fn pending_paths(&self) -> &HashSet<PathBuf> {
        &self.pending
    }

    pub(super) fn sync_workspace(&mut self, root: Option<&Path>, revision: u64) {
        let same_root = match (self.root.as_deref(), root) {
            (Some(current), Some(next)) => mochi_core::paths::paths_equal(current, next),
            (None, None) => true,
            _ => false,
        };
        if same_root
            && self.tree_revision == Some(revision)
            && (self.request_tx.is_some() || root.is_none())
        {
            return;
        }
        if same_root && self.tree_revision != Some(revision) && self.request_tx.is_some() {
            self.tree_revision = Some(revision);
            if let Some(current_revision) = &self.current_revision {
                current_revision.store(revision, std::sync::atomic::Ordering::Relaxed);
            }
            self.requested.clear();
            self.pending.clear();
            self.values.clear();
            return;
        }
        self.stop_worker();
        self.generation = self.generation.wrapping_add(1);
        self.root = root.map(Path::to_path_buf);
        self.tree_revision = Some(revision);
        self.requested.clear();
        self.pending.clear();
        self.values.clear();

        let Some(root) = root.map(Path::to_path_buf) else {
            return;
        };
        let generation = self.generation;
        let (request_tx, request_rx) = std::sync::mpsc::channel::<(u64, PathBuf)>();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let current_revision = Arc::new(std::sync::atomic::AtomicU64::new(revision));
        let worker_revision = Arc::clone(&current_revision);
        let spawned = std::thread::Builder::new()
            .name("mochi-folder-counts".into())
            .spawn(move || loop {
                if worker_cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let Ok((revision, path)) = request_rx.recv() else {
                    break;
                };
                if worker_cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                if revision != worker_revision.load(std::sync::atomic::Ordering::Relaxed) {
                    continue;
                }
                let result = crate::shell::count_tree_children(&root, &path)
                    .map_err(|error| error.to_string());
                if worker_cancel.load(std::sync::atomic::Ordering::Relaxed)
                    || revision != worker_revision.load(std::sync::atomic::Ordering::Relaxed)
                    || result_tx
                        .send((generation, revision, path, result))
                        .is_err()
                {
                    break;
                }
            });
        if spawned.is_ok() {
            self.request_tx = Some(request_tx);
            self.result_rx = Some(result_rx);
            self.cancel = Some(cancel);
            self.current_revision = Some(current_revision);
        }
    }

    pub(super) fn request(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let Some(tx) = self.request_tx.as_ref() else {
            return;
        };
        for path in paths {
            if !self.requested.insert(path.clone()) {
                continue;
            }
            self.pending.insert(path.clone());
            if tx
                .send((self.tree_revision.unwrap_or_default(), path.clone()))
                .is_err()
            {
                self.pending.remove(&path);
                self.requested.remove(&path);
                break;
            }
        }
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = self.result_rx.as_ref() else {
            return false;
        };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok((generation, revision, path, result)) => {
                    if generation != self.generation || self.tree_revision != Some(revision) {
                        continue;
                    }
                    self.pending.remove(&path);
                    if let Ok(count) = result {
                        changed |= self.values.insert(path, count) != Some(count);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.request_tx = None;
                    self.result_rx = None;
                    self.cancel = None;
                    self.pending.clear();
                    break;
                }
            }
        }
        changed
    }

    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn stop_worker(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.request_tx = None;
        self.result_rx = None;
        self.current_revision = None;
    }
}

impl Drop for SidebarFolderCounts {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

/// 侧栏自己的状态。
pub(super) struct SidebarState {
    pub(super) scroll: f32,
    pub(super) search: TextField,
    pub(super) hover: Option<usize>,
    /// Hovered action in the tree header; row hover remains in `hover`.
    pub(super) action_hover: Option<SidebarHit>,
    pub(super) editing: Option<Editing>,
    pub(super) layout: SidebarLayout,
    pub(super) tree_drag: Option<SidebarTreeDrag>,
    pub(super) tree_drag_timer: Option<u32>,
    pub(super) folder_counts: SidebarFolderCounts,
    pub(super) expanding_levels: bool,
    pub(super) reveal_editor: bool,
    pub(super) reveal_selected: bool,
    pub(super) script_markers: super::tree_preferences::ScriptMarkers,
}

impl Default for SidebarState {
    fn default() -> Self {
        let mut search = TextField::localized("app.sidebar.search_placeholder");
        search.style = TextStyle::Label;
        SidebarState {
            scroll: 0.0,
            search,
            hover: None,
            action_hover: None,
            editing: None,
            layout: SidebarLayout::default(),
            tree_drag: None,
            tree_drag_timer: None,
            folder_counts: SidebarFolderCounts::default(),
            expanding_levels: true,
            reveal_editor: false,
            reveal_selected: false,
            script_markers: Default::default(),
        }
    }
}

/// 导航轨自己的状态。
pub(super) struct NavState {
    pub(super) unread_root: Option<PathBuf>,
    pub(super) unread_stamp: Option<mochi_core::document_unread::FileStamp>,
    pub(super) unread: mochi_core::document_unread::Snapshot,
    pub(super) library_drag: Option<navigation_drag::LibraryDrag>,
    pub(super) drag_timer: Option<u32>,
    /// 最近一次绘制的导航列表中各行的稳定 ID。
    pub(super) painted_libraries: Vec<String>,
    /// 展开的库类型。默认只展开知识库。
    pub(super) expanded_types: HashSet<String>,
    pub(super) creating: Option<CreatingLibrary>,
    pub(super) scroll: f32,
    pub(super) inbox_count: usize,
}

pub(super) struct CreatingLibrary {
    pub(super) type_id: String,
    pub(super) field: TextField,
    pub(super) error: String,
}

impl Default for NavState {
    fn default() -> Self {
        NavState {
            unread_root: None,
            unread_stamp: None,
            unread: Default::default(),
            library_drag: None,
            drag_timer: None,
            painted_libraries: Vec::new(),
            expanded_types: [navigation::DEFAULT_EXPANDED_TYPE.to_owned()]
                .into_iter()
                .collect(),
            creating: None,
            scroll: 0.0,
            inbox_count: 0,
        }
    }
}
