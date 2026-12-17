//! macOS AppKit 壳（阶段 2）：单窗口 · 标准窗口 + 文档区，不接 chrome。
//!
//! 线程规则（`03` §2.7）：AppKit 对象与 `Session`/`Document` 只在主线程；
//! 后台要改状态只走 `event::post(UserEvent)`（主队列）。
//! 这个模块里没有裸指针跨线程传递；所有状态在 `thread_local`。

pub mod actions;
pub mod app;
pub mod c006_drive;
pub mod c008_drive;
pub mod c009_drive;
pub mod c010_drive;
pub mod c012_drive;
pub mod conflict_bar;
pub mod graph_page;
pub mod embed_editor;
pub mod edit;
pub mod event;
pub mod file_actions;
pub mod pages;
pub mod pointer;
pub mod save;
pub mod c007_drive;
pub mod host;
pub mod signal;
pub mod state;
pub mod tabs;
pub mod text_input;
pub mod title_edit;
pub mod timers;
pub mod view;
pub mod window;

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadOnly;
use objc2::ClassType;
use objc2_app_kit::{NSMenu, NSMenuItem, NSWindow};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
    CGImageAlphaInfo, CGImageByteOrderInfo,
};
use objc2_foundation::{NSString, NSTimer};
use objc2_quartz_core::CADisplayLink;

use crate::ui::draw::DrawList;
use crate::platform_macos::app::AppDelegate;
use crate::platform_macos::state::{FindOverlay, Overlay, Session};
use crate::platform_macos::tabs::MainView;
use crate::platform_macos::view::DocView;

/// 鼠标按下后的结果（演示 / 文稿共用的互动块路由）。
/// `Source(range)` 的范围属于按下时那个 `Document` 的 `source`（演示 = slide markdown）。
pub enum PointerResult {
    Source(std::ops::Range<usize>),
    Consumed,
    Passed,
}

/// C-009 #37：演示激光笔的单点寿命（与上游 `LASER_TRAIL_LIFE` 同口径）。
const PRESENTATION_LASER_LIFE: std::time::Duration = std::time::Duration::from_millis(360);

/// 一帧 CGImage 及其几何（用于判断缓存是否还新鲜）。
pub struct FrameImage {
    pub image: CFRetained<CGImage>,
    pub width_px: u32,
    pub height_px: u32,
    pub logical_width: f32,
    pub logical_height: f32,
    pub scale: f32,
}

/// 整个 macOS 壳的唯一可变状态（主线程独占）。
pub struct Runtime {
    pub session: Session,
    pub window: Option<Retained<NSWindow>>,
    pub view: Option<Retained<DocView>>,
    pub display_link: Option<Retained<CADisplayLink>>,
    pub delegate: Option<Retained<AppDelegate>>,
    pub workspace: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub files_menu: Option<Retained<NSMenu>>,
    pub frame: Option<FrameImage>,
    /// 有状态变化、下一帧需要重画（display link 的 `frame_pending`）。
    pub dirty: bool,
    pub window_closed: bool,
    pub terminating: bool,
    pub last_frame_ms: f64,
    pub frame_count: u64,
    pub timers: Vec<Retained<NSTimer>>,
    /// 独立的互动页（`.html` + `<meta name="mochi-interactive">` → `ui::interactive::State`）。
    pub interactive_page: Option<crate::ui::interactive::State>,
    /// 互动页的 hover 命中（`State::paint` 的 `hover` 参数）。
    pub interactive_hover: Option<crate::ui::interactive::Hit>,
    /// C-009 #37：独立 `.html` 互动页的 ⌘F 查找状态（无 tab 时使用）。
    pub interactive_find: crate::platform_macos::text_input::FindState,
    // ---- C-007：三态 + 每标签状态 ----
    pub main_view: tabs::MainView,
    pub tabs: Vec<tabs::TabState>,
    pub active: Option<usize>,
    /// Welcome 主题切换（不持久化）；ChromeState.dark 同值。
    pub dark: bool,
    /// View → 右侧栏：反转 outline_in_ai_sidebar。
    pub outline_visible: bool,
    pub welcome_hover: Option<crate::ui::welcome::WelcomeHit>,
    pub sidebar_expanded: std::collections::HashSet<PathBuf>,
    pub sidebar_scroll: f32,
    pub nav_scroll: f32,
    pub home_scroll: f32,
    pub home_hover: Option<usize>,
    pub home_snapshot: Option<HomeSnapshot>,
    /// C-014: 工作区知识图谱的页面状态（真实文件/链接 + 缩放/平移/筛选）。
    pub workspace_graph: crate::ui::workspace_graph::State,
    /// C-014: 打开文件树右键菜单时的目标；菜单的「重命名…」动作读取它。
    pub context_menu_path: Option<PathBuf>,
    /// Mouse-down modifiers for graph selection (source: Shift-click toggles
    /// selected nodes and Shift-drag starts a marquee).
    pub graph_shift_down: bool,
    pub recent: Vec<PathBuf>,
    pub last_external_poll: Instant,
    pub chrome_cache: Option<crate::ui::chrome::Chrome>,
    // ---- C-008：chrome 交互接线 ----
    /// 进页前的主画面（Esc / ← 返回它）。
    pub page_return: Option<tabs::MainView>,
    /// 导航轨折叠：None = 沿用三态默认（Editor 折叠 / 其它展开）。
    pub nav_collapsed: Option<bool>,
    /// 「知识库」类型分组是否展开（nav 的 TypeHeader 点击）。
    pub nav_type_expanded: bool,
    pub nav_hover: Option<crate::ui::navigation::NavHit>,
    pub sidebar_hover: Option<crate::ui::sidebar::SidebarHit>,
    pub sidebar_hover_row: Option<usize>,
    pub sidebar_search: crate::ui::widgets::TextField,
    pub sidebar_search_focused: bool,
    /// C-014: 文件树行的内联编辑（重命名）状态；由共享 `ui::sidebar` 绘制。
    pub sidebar_edit: Option<crate::ui::sidebar::Editing>,
    /// C-016: 文档顶部文件名标题的行内编辑（源码 app/title.rs 同款）。
    pub title_edit: Option<title_edit::TitleEditing>,
    /// Filename-title renames participate in ⌘Z / ⇧⌘Z when the document's
    /// text undo stack has nothing newer.
    pub title_rename_undo: Vec<(PathBuf, PathBuf)>,
    pub title_rename_redo: Vec<(PathBuf, PathBuf)>,
    pub sidebar_all_expanded: bool,
    pub right_toolbar_hover: Option<crate::ui::chrome::RightPanel>,
    /// 三处 panel 宽度（本轮只活在本进程）。
    pub navigation_width: f32,
    pub sidebar_width: f32,
    pub ai_panel_width: f32,
    /// 正在拖的 resize 边。
    pub resize_drag: Option<ResizeDrag>,
    /// 命令面板 overlay（C-008）。
    pub command: Option<crate::ui::command::State>,
    /// Welcome 的 CLI agent 检测结果（RefreshAgents 填）。
    pub welcome_agents: Vec<crate::ui::welcome::DetectedAgent>,
    /// C-008：当前该显示的光标形状。
    pub cursor_kind: CursorKind,
    /// C-009 #42：冲突条当前悬停的按钮（只影响画法 / 光标）。
    pub conflict_hover: Option<conflict_bar::ConflictAction>,
    /// C-009 #37：演示顶栏按钮的悬停命中与最近指针位置（激光笔尖）。
    pub deck_hover: Option<crate::ui::doc_lens::DeckHit>,
    pub pointer_pos: Option<(f32, f32)>,
    /// C-008 证据：display link 回调进入 with_runtime 的次数（证明 modal 里的重入）。
    pub display_ticks: u64,
}

/// C-008：鼠标光标形状（hover 时由 pointer_moved 设置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorKind {
    #[default]
    Arrow,
    Pointing,
    ResizeHorizontal,
}

/// C-008：正在拖的 chrome resize 边。
#[derive(Debug, Clone, Copy)]
pub struct ResizeDrag {
    pub key: crate::ui::layout::NodeKey,
    pub grab_offset: f32,
}

/// Home 仪表盘的数据快照（工作区打开时算一次；`chrono::Local::now()` 的「今天」）。
pub struct HomeSnapshot {
    pub dashboard: crate::ui::home::Dashboard,
    pub analytics: mochi_core::analytics::HomeAnalytics,
}

/// C-009 #37：演示顶栏 / 舞台几何（pointer hover、按键与帧绘制共用同一份布局）。
struct PresentationGeometry {
    editor: crate::ui::layout::Rect,
    stage: crate::ui::doc_lens::SlideStageLayout,
    deck: crate::ui::doc_lens::DeckBarLayout,
    zen: crate::ui::doc_lens::ZenDeckColors,
}

thread_local! {
    static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

/// 主线程上访问全局状态。只允许在主线程调用（未初始化时 panic，属于编程错误）。
pub fn with_runtime<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RUNTIME.with(|cell| {
        let mut guard = cell.borrow_mut();
        let runtime = guard
            .as_mut()
            .expect("platform_macos: runtime not initialized");
        f(runtime)
    })
}

pub fn install_runtime(runtime: Runtime) {
    RUNTIME.with(|cell| *cell.borrow_mut() = Some(runtime));
}

fn any_ref<T: ?Sized>(object: &T) -> &AnyObject {
    // SAFETY: objc2 的所有对象指针都是同宽的 `id`；AnyObject 是动态根类型。
    unsafe { &*(object as *const T as *const AnyObject) }
}

impl Runtime {
    pub fn new(session: Session) -> Self {
        Self {
            session,
            window: None,
            view: None,
            display_link: None,
            delegate: None,
            workspace: None,
            files: Vec::new(),
            files_menu: None,
            frame: None,
            dirty: true,
            window_closed: false,
            terminating: false,
            last_frame_ms: 0.0,
            frame_count: 0,
            timers: Vec::new(),
            interactive_page: None,
            interactive_hover: None,
            interactive_find: crate::platform_macos::text_input::FindState::default(),
            main_view: tabs::MainView::Welcome,
            tabs: Vec::new(),
            active: None,
            dark: false,
            outline_visible: true,
            welcome_hover: None,
            sidebar_expanded: std::collections::HashSet::new(),
            sidebar_scroll: 0.0,
            nav_scroll: 0.0,
            home_scroll: 0.0,
            home_hover: None,
            home_snapshot: None,
            workspace_graph: crate::ui::workspace_graph::State::default(),
            context_menu_path: None,
            graph_shift_down: false,
            recent: Vec::new(),
            last_external_poll: Instant::now(),
            chrome_cache: None,
            page_return: None,
            nav_collapsed: None,
            nav_type_expanded: true,
            nav_hover: None,
            sidebar_hover: None,
            sidebar_hover_row: None,
            sidebar_search: crate::ui::widgets::TextField::new(""),
            sidebar_search_focused: false,
            sidebar_edit: None,
            title_edit: None,
            title_rename_undo: Vec::new(),
            title_rename_redo: Vec::new(),
            sidebar_all_expanded: false,
            right_toolbar_hover: None,
            navigation_width: crate::ui::theme::tokens().layout.navigation_width,
            sidebar_width: crate::ui::theme::tokens().layout.sidebar_width,
            ai_panel_width: crate::ui::theme::tokens().layout.ai_panel_width,
            resize_drag: None,
            command: None,
            welcome_agents: Vec::new(),
            cursor_kind: CursorKind::Arrow,
            conflict_hover: None,
            deck_hover: None,
            pointer_pos: None,
            display_ticks: 0,
        }
    }

    pub fn active_tab(&self) -> Option<&crate::platform_macos::tabs::TabState> {
        self.active.and_then(|index| self.tabs.get(index))
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut crate::platform_macos::tabs::TabState> {
        let index = self.active?;
        self.tabs.get_mut(index)
    }

    /// C-009 #37：当前查找输入状态。独立互动页优先（它不是普通 tab）。
    pub fn find_state(&self) -> Option<&crate::platform_macos::text_input::FindState> {
        if self.main_view == tabs::MainView::Editor && self.interactive_page.is_some() {
            Some(&self.interactive_find)
        } else {
            self.active_tab().map(|tab| &tab.find)
        }
    }

    pub fn find_state_mut(&mut self) -> Option<&mut crate::platform_macos::text_input::FindState> {
        if self.main_view == tabs::MainView::Editor && self.interactive_page.is_some() {
            Some(&mut self.interactive_find)
        } else {
            self.active_tab_mut().map(|tab| &mut tab.find)
        }
    }

    pub fn find_is_active(&self) -> bool {
        self.find_state().is_some_and(|find| find.active)
    }

    pub fn viewport_size(&self) -> (f32, f32) {
        match &self.view {
            Some(view) => {
                let bounds = view.bounds();
                (
                    (bounds.size.width as f32).max(1.0),
                    (bounds.size.height as f32).max(1.0),
                )
            }
            None => (960.0, 700.0),
        }
    }

    pub fn backing_scale(&self) -> f32 {
        self.window
            .as_ref()
            .map(|window| window.backingScaleFactor() as f32)
            .unwrap_or(1.0)
            .max(0.5)
    }

    pub fn document_title(&self) -> String {
        if let Some(page) = &self.interactive_page {
            if let Some(name) = page.path().file_name() {
                return name.to_string_lossy().into_owned();
            }
        }
        match self.main_view {
            tabs::MainView::Welcome => "Inkcove".to_owned(),
            tabs::MainView::Home => self
                .workspace
                .as_ref()
                .and_then(|ws| ws.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Inkcove".to_owned()),
            tabs::MainView::Editor => self
                .active_tab()
                .and_then(|tab| tab.path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Inkcove".to_owned()),
            tabs::MainView::Page(page) => page.title(),
        }
    }


    pub fn update_title(&self) {
        if let Some(window) = &self.window {
            window.setTitle(&NSString::from_str(&self.document_title()));
        }
    }

    fn is_interactive_html(path: &Path) -> bool {
        let html = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"));
        html && crate::ui::interactive::is_interactive_file(path)
    }

    /// 打开一篇文件（读文件 → parse → layout → 首帧）。失败只记录，不 panic。
    /// 打开一篇文件：独立互动页走旧路；否则进 tab（同一路径单 tab）→ Editor。
    pub fn open_path(&mut self, path: &Path) -> bool {
        let opened_at = Instant::now();
        let (width, _height) = self.viewport_size();
        // 独立的互动页（`.html` + `<meta name="mochi-interactive">`）：另一条渲染管线
        // （`ui::interactive::State` → `Scene/Op` → `DrawList::canvas` → Skia 回放）。
        if Self::is_interactive_html(path) {
            self.interactive_hover = None;
            self.interactive_find.clear();
            self.interactive_page = Some(crate::ui::interactive::State::load(path));
            self.main_view = tabs::MainView::Editor;
            self.dirty = true;
            self.update_title();
            eprintln!("[inkcove] opened interactive page {}", path.display());
            return true;
        }
        self.interactive_page = None;
        self.interactive_hover = None;
        self.interactive_find.clear();
        // 没有工作区时，把文件所在目录当作工作区收 files（C-007 §2.3 第 2 条）。
        if self.workspace.is_none() {
            if let Some(parent) = path.parent() {
                self.open_workspace(parent);
            }
        }
        // 单路径锁：同一规范化路径只开一个 tab → 切到旧 tab。
        let key = tabs::canonical_key(path);
        if let Some(index) = self.tabs.iter().position(|tab| tab.canonical == key) {
            self.active = Some(index);
            self.main_view = tabs::MainView::Editor;
            self.ensure_ancestors_expanded(path);
            self.dirty = true;
            self.update_title();
            eprintln!("[inkcove] switched to existing tab {} (same path)", path.display());
            return true;
        }
        match tabs::TabState::open(&self.session.backend, path, width) {
            Ok(tab) => {
                let index = self.tabs.len();
                self.tabs.push(tab);
                self.active = Some(index);
                self.main_view = tabs::MainView::Editor;
                self.ensure_ancestors_expanded(path);
                self.dirty = true;
                self.update_title();
                eprintln!(
                    "[inkcove] opened {} (layout {:.0}pt) in {:.0}ms",
                    path.display(),
                    self.tabs[index].document.layout.height,
                    opened_at.elapsed().as_secs_f64() * 1000.0
                );
                true
            }
            Err(error) => {
                eprintln!("[inkcove] open failed {}: {error:#}", path.display());
                false
            }
        }
    }

    /// 把路径的所有祖先目录（工作区内）加入侧栏展开集合。
    pub fn ensure_ancestors_expanded(&mut self, path: &Path) {
        let Some(workspace) = &self.workspace else { return };
        let mut ancestors: Vec<PathBuf> = Vec::new();
        let mut current = path.parent();
        while let Some(dir) = current {
            if dir == workspace.as_path() || !dir.starts_with(workspace) {
                break;
            }
            ancestors.push(dir.to_path_buf());
            current = dir.parent();
        }
        for dir in ancestors {
            self.sidebar_expanded.insert(dir);
        }
    }


    /// 打开一个工作区目录：递归找文档文件（File 菜单里列出），并打开第一篇。
    /// 打开一个工作区目录：递归找文档文件 → **Home**（不再自动开 files[0]）。
    pub fn open_workspace(&mut self, dir: &Path) {
        let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        let mut files = Vec::new();
        collect_documents(&dir, 0, &mut files);
        files.sort();
        files.dedup();
        files.truncate(200);
        self.workspace = Some(dir.clone());
        self.files = files;
        // 换工作区 → 丢掉旧 tabs / 所有每 tab 状态。
        self.tabs.clear();
        self.active = None;
        self.interactive_page = None;
        self.interactive_hover = None;
        self.main_view = tabs::MainView::Home;
        self.sidebar_expanded.clear();
        // 默认展开方式：根下一级目录全部展开 + 打开文件时补它的祖先路径。
        let mut dirs: Vec<PathBuf> = self
            .files
            .iter()
            .filter_map(|file| file.strip_prefix(&dir).ok())
            .filter(|rel| rel.components().count() > 1)
            .filter_map(|rel| rel.components().next().map(|first| dir.join(first.as_os_str())))
            .collect();
        dirs.sort();
        dirs.dedup();
        self.sidebar_expanded.extend(dirs);
        self.sidebar_scroll = 0.0;
        self.nav_scroll = 0.0;
        self.home_scroll = 0.0;
        self.home_hover = None;
        self.home_snapshot = None;
        self.rebuild_files_menu();
        self.remember_recent_workspace(&dir);
        self.save_recent_state();
        self.dirty = true;
        self.update_title();
        eprintln!(
            "[inkcove] workspace {} ({} files) -> Home",
            dir.display(),
            self.files.len()
        );
    }


    pub fn rebuild_files_menu(&mut self) {
        let Some(menu) = self.files_menu.clone() else {
            return;
        };
        menu.removeAllItems();
        let Some(delegate) = self.delegate.clone() else {
            return;
        };
        let root = self.workspace.clone().unwrap_or_default();
        for (index, file) in self.files.iter().enumerate() {
            let label = file
                .strip_prefix(&root)
                .unwrap_or(file)
                .to_string_lossy()
                .into_owned();
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(objc2::MainThreadMarker::new().expect("main thread")),
                    &NSString::from_str(&label),
                    Some(objc2::sel!(openWorkspaceFile:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(index as isize);
            unsafe { item.setTarget(Some(any_ref(&*delegate))) };
            menu.addItem(&item);
        }
    }

    /// 计算（或复用）当前帧的 CGImage。返回是否成功。
    /// 一帧：按三态分派（欢迎 → 全窗 welcome；Home → chrome nav + home；Editor →
    /// chrome 整屏 + 当前 lens（文稿 = DocPane 编辑 / 演示 / 导图）或独立互动页）。
    pub fn ensure_frame(&mut self, width: f32, height: f32, scale: f32) -> bool {
        match self.main_view {
            MainView::Welcome => return self.ensure_welcome_frame(width, height, scale),
            MainView::Home => return self.ensure_home_frame(width, height, scale),
            MainView::Page(page) => return self.ensure_page_frame(page, width, height, scale),
            MainView::Editor => {}
        }
        if self.interactive_page.is_some() {
            return self.ensure_interactive_frame(width, height, scale);
        }
        let lens = match self.active_tab() {
            Some(tab) => tab.lens,
            None => {
                self.frame = None;
                return false;
            }
        };
        match lens {
            crate::ui::doc_lens::DocLens::Presentation => {
                self.ensure_presentation_frame(width, height, scale)
            }
            crate::ui::doc_lens::DocLens::MindMap => {
                self.ensure_mindmap_frame(width, height, scale)
            }
            crate::ui::doc_lens::DocLens::Manuscript => {
                self.ensure_manuscript_frame(width, height, scale)
            }
        }
    }


    /// 显示链接每帧：把到期的互动块计时器 tick 掉（文稿 + 当前 slide + 独立互动页）。
    /// 返回是否有状态变化；有就把 `dirty` 置位（调用方照旧看 `runtime.dirty` 要不要重画）。
    pub fn tick_embeds(&mut self) -> bool {
        let mut changed = false;
        if let Some(tab) = self.active.and_then(|index| self.tabs.get_mut(index)) {
            if tab.document.embeds.tick() {
                changed = true;
            }
            if tab.lens == crate::ui::doc_lens::DocLens::Presentation
                && tab
                    .slide_docs
                    .get(&tab.slide_index)
                    .is_some_and(|doc| doc.embeds.tick())
            {
                changed = true;
            }
        }
        if let Some(page) = &self.interactive_page {
            if page.tick() {
                changed = true;
            }
        }
        let now = Instant::now();
        for tab in &mut self.tabs {
            if tab.laser_trail.is_empty() {
                continue;
            }
            let before = tab.laser_trail.len();
            tab.laser_trail
                .retain(|&(_, _, at)| now.saturating_duration_since(at) < PRESENTATION_LASER_LIFE);
            if tab.laser_trail.len() != before {
                changed = true;
            }
        }
        if changed {
            self.dirty = true;
        }
        changed
    }


    // ------------------------------------------------------------------
    // 文档三视图（doc_lens）：演示 / 导图
    // ------------------------------------------------------------------

    /// 切到某个透镜（视图）。演示的 slides 在这一步按源码 `split_markdown_slides` 切好。
    /// 切到某个透镜（视图）。每 tab 独立（C-007 §2.3 第 3 条）。
    pub fn set_lens(&mut self, lens: crate::ui::doc_lens::DocLens) -> bool {
        if self.interactive_page.is_some() {
            return false;
        }
        let Some(i) = self.active else { return false };
        let Some(tab) = self.tabs.get(i) else { return false };
        if tab.lens == lens {
            return false;
        }
        if lens == crate::ui::doc_lens::DocLens::Presentation && tab.slides.is_empty() {
            let title = tab
                .path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "演示".to_owned());
            let slides =
                mochi_core::markdown_mindmap::split_markdown_slides(&title, &tab.document.source);
            let tab = &mut self.tabs[i];
            tab.slides = slides;
            tab.slide_index = 0;
            tab.slide_scroll = 0.0;
            tab.slide_docs.clear();
        }
        if lens == crate::ui::doc_lens::DocLens::MindMap && self.tabs[i].mindmap.is_none() {
            let tab = &self.tabs[i];
            let title = tab
                .path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (mm_doc, _meta) =
                mochi_core::markdown_mindmap::markdown_to_mindmap(&title, &tab.document.source);
            let state = crate::ui::mindmap_view::State::from_document(mm_doc);
            self.tabs[i].mindmap = Some(state);
        }
        self.tabs[i].lens = lens;
        self.deck_hover = None;
        self.dirty = true;
        true
    }


    /// 演示：切换当前页（Δ，边界夹住；不循环——与源码 `run_deck_hit` 一致）。
    /// 演示：切换当前页（Δ，边界夹住；不循环——与源码 `run_deck_hit` 一致）。
    pub fn slide_step(&mut self, delta: isize) -> bool {
        let changed = {
            let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) else {
                return false;
            };
            if tab.slides.is_empty() {
                return false;
            }
            let last = tab.slides.len() - 1;
            let next = (tab.slide_index as isize + delta).clamp(0, last as isize) as usize;
            if next == tab.slide_index {
                return false;
            }
            tab.slide_index = next;
            tab.slide_scroll = 0.0;
            tab.spotlight_target = None;
            tab.laser_trail.clear();
            tab.find.current = None;
            true
        };
        if changed {
            self.dirty = true;
        }
        changed
    }


    pub fn slide_goto(&mut self, index: usize) -> bool {
        let changed = {
            let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) else {
                return false;
            };
            if index >= tab.slides.len() || index == tab.slide_index {
                return false;
            }
            tab.slide_index = index;
            tab.slide_scroll = 0.0;
            tab.spotlight_target = None;
            tab.laser_trail.clear();
            tab.find.current = None;
            true
        };
        if changed {
            self.dirty = true;
        }
        changed
    }

    /// C-009 #37：演示当前 tab 的顶栏、舞台和配色。只读，不改布局缓存。
    fn presentation_geometry(&self, width: f32, height: f32) -> Option<PresentationGeometry> {
        let tab = self.active_tab()?;
        if tab.lens != crate::ui::doc_lens::DocLens::Presentation || tab.slides.is_empty() {
            return None;
        }
        let cs = self.chrome_state();
        let chrome = self.build_chrome(width, height);
        let palette = crate::ui::theme::configured_palette(cs.dark);
        let zen = crate::ui::doc_lens::resolve_zen_colors(&palette, tab.presentation_theme);
        let editor = chrome.tree.rect(chrome.editor);
        let bar = crate::ui::layout::Rect::new(
            editor.left,
            editor.top,
            editor.right,
            editor.top + crate::ui::toolbar::HEIGHT.min(editor.height()),
        );
        let area = crate::ui::layout::Rect::new(
            editor.left,
            bar.bottom,
            editor.right,
            editor.bottom,
        );
        let stage = crate::ui::doc_lens::layout_slide_stage(
            area,
            tab.slides.len().max(1),
            tab.slides.get(tab.slide_index).is_some_and(|s| s.is_cover),
        );
        let deck = crate::ui::doc_lens::layout_deck_topbar(
            bar,
            editor.width() - 12.0,
            zen.is_inkstone,
        );
        Some(PresentationGeometry {
            editor,
            stage,
            deck,
            zen,
        })
    }

    /// C-009 #37：G/S 与演示顶栏按钮都走这个开关。
    pub fn toggle_presentation_spotlight(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        if tab.lens != crate::ui::doc_lens::DocLens::Presentation {
            return false;
        }
        tab.spotlight_enabled = !tab.spotlight_enabled;
        if !tab.spotlight_enabled {
            tab.spotlight_target = None;
        }
        self.dirty = true;
        true
    }

    /// C-009 #37：L 与演示顶栏按钮；关闭时清空轨迹。
    pub fn toggle_presentation_laser(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        if tab.lens != crate::ui::doc_lens::DocLens::Presentation {
            return false;
        }
        tab.laser_enabled = !tab.laser_enabled;
        if !tab.laser_enabled {
            tab.laser_trail.clear();
        }
        self.dirty = true;
        true
    }

    /// C-009 #37：T 与演示顶栏按钮，在砚池黑 / 宣纸白之间切；不影响全局主题。
    pub fn toggle_presentation_theme(&mut self) -> bool {
        let dark = self.dark;
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        if tab.lens != crate::ui::doc_lens::DocLens::Presentation {
            return false;
        }
        let currently_inkstone = match tab.presentation_theme {
            crate::ui::doc_lens::PresentationTheme::Auto => dark,
            crate::ui::doc_lens::PresentationTheme::XuanPaper => false,
            crate::ui::doc_lens::PresentationTheme::Inkstone => true,
        };
        tab.presentation_theme = if currently_inkstone {
            crate::ui::doc_lens::PresentationTheme::XuanPaper
        } else {
            crate::ui::doc_lens::PresentationTheme::Inkstone
        };
        self.dirty = true;
        true
    }

    /// 聚光灯开启时 ↑↓ 在代码行间移动目标，并在目标离屏时滚动。
    pub fn step_presentation_spotlight(&mut self, down: bool) -> bool {
        let (width, height) = self.viewport_size();
        let Some(geometry) = self.presentation_geometry(width, height) else {
            return false;
        };
        let Some(index) = self.active else {
            return false;
        };
        if !self.tabs[index].spotlight_enabled {
            return false;
        }
        let slide_index = self.tabs[index].slide_index;
        let slide_scroll = self.tabs[index].slide_scroll;
        let Some(doc) = self.tabs[index].slide_docs.get(&slide_index) else {
            return false;
        };
        let lines =
            presentation_code_lines(doc, geometry.stage.content_rect, slide_scroll);
        if lines.is_empty() {
            return false;
        }
        let current = self.tabs[index].spotlight_target;
        let pos = current
            .and_then(|(b, l)| lines.iter().position(|&(bi, li, _, _)| (bi, li) == (b, l)))
            .unwrap_or(0);
        let next = if current.is_none() {
            0
        } else if down {
            (pos + 1).min(lines.len() - 1)
        } else {
            pos.saturating_sub(1)
        };
        let (block, line, _, rect) = lines[next];
        let content = geometry.stage.content_rect;
        let max_scroll = doc.max_scroll(content.height());
        let tab = &mut self.tabs[index];
        tab.spotlight_target = Some((block, line));
        if rect.bottom > content.bottom - 20.0 {
            tab.slide_scroll =
                (tab.slide_scroll + (rect.bottom - (content.bottom - 20.0))).clamp(0.0, max_scroll);
        } else if rect.top < content.top + 20.0 {
            tab.slide_scroll =
                (tab.slide_scroll - ((content.top + 20.0) - rect.top)).clamp(0.0, max_scroll);
        }
        self.dirty = true;
        true
    }

    /// C-009 #37：导图视角的 ⌘+/⌘−/⌘0（兼容数字键盘的 + / -）。
    pub fn mindmap_shortcut(&mut self, vk: u16, _shift: bool) -> bool {
        if !self
            .active_tab()
            .is_some_and(|tab| tab.lens == crate::ui::doc_lens::DocLens::MindMap)
        {
            return false;
        }
        let (width, height) = self.viewport_size();
        let editor = self.editor_area(width, height);
        let (cx, cy) = (
            (editor.left + editor.right) * 0.5,
            (editor.top + editor.bottom) * 0.5,
        );
        let Some(index) = self.active else {
            return false;
        };
        let changed = self.tabs[index].mindmap.as_mut().is_some_and(|state| match vk {
            0xBB | 0x6B => state.zoom_at(editor, cx, cy, 1.2),
            0xBD | 0x6D => state.zoom_at(editor, cx, cy, 1.0 / 1.2),
            0x30 => state.reset_view(),
            _ => false,
        });
        if changed {
            self.dirty = true;
        }
        changed
    }

    /// C-009 #37：导图里 Ctrl/⌘ + 滚轮以指针为锚缩放（与导图提示「Ctrl + 滚轮缩放」和源口径一致）。
    pub fn mindmap_wheel(&mut self, x: f32, y: f32, notches: f32) -> bool {
        if notches.abs() < 1e-4
            || !self
                .active_tab()
                .is_some_and(|tab| tab.lens == crate::ui::doc_lens::DocLens::MindMap)
        {
            return false;
        }
        let (width, height) = self.viewport_size();
        let editor = self.editor_area(width, height);
        let Some(index) = self.active else { return false };
        let changed = self.tabs[index].mindmap.as_mut().is_some_and(|state| {
            state.zoom_at(editor, x, y, 1.2_f64.powf(f64::from(notches)))
        });
        if changed {
            self.dirty = true;
        }
        changed
    }


    /// 演示页内滚动（像素）。返回是否有变化。
    /// 演示页内滚动（像素）。返回是否有变化。
    pub fn presentation_scroll(&mut self, delta: f32) -> bool {
        let (width, height) = self.viewport_size();
        let editor = self.editor_area(width, height);
        let changed = {
            let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) else {
                return false;
            };
            let max = match tab.slide_docs.get(&tab.slide_index) {
                Some(doc) => {
                    let bar = (crate::ui::toolbar::HEIGHT).min(editor.height());
                    let area = crate::ui::layout::Rect::new(editor.left, editor.top + bar, editor.right, editor.bottom);
                    let stage = crate::ui::doc_lens::layout_slide_stage(
                        area,
                        tab.slides.len().max(1),
                        tab.slides.get(tab.slide_index).is_some_and(|s| s.is_cover),
                    );
                    doc.max_scroll(stage.content_rect.height())
                }
                None => 0.0,
            };
            let next = (tab.slide_scroll + delta).clamp(0.0, max.max(0.0));
            if (next - tab.slide_scroll).abs() < 0.01 {
                false
            } else {
                tab.slide_scroll = next;
                true
            }
        };
        if changed {
            self.dirty = true;
        }
        changed
    }


    /// 演示模式的键盘（Windows `presentation_key` 的 macOS 版）：VK 码 → 换页 / 滚动 / 返回文稿。
    /// 演示模式的键盘（Windows `presentation_key` 的 macOS 版）：VK 码 → 换页 / 滚动 / 返回文稿。
    pub fn presentation_key(&mut self, vk: u16, shift: bool) -> bool {
        if self.active_tab().is_none_or(|tab| tab.lens != crate::ui::doc_lens::DocLens::Presentation) {
            return false;
        }
        if matches!(vk, 0x26 | 0x28) && self.step_presentation_spotlight(vk == 0x28) {
            return true;
        }
        match vk {
            0x1B => {
                if let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    tab.lens = crate::ui::doc_lens::DocLens::Manuscript;
                }
                self.dirty = true;
                true
            }
            0x27 | 0x22 | 0x4E => {
                self.slide_step(1);
                true
            }
            0x25 | 0x21 | 0x08 | 0x50 => {
                self.slide_step(-1);
                true
            }
            0x20 => {
                self.slide_step(if shift { -1 } else { 1 });
                true
            }
            0x24 => {
                self.slide_goto(0);
                true
            }
            0x23 => {
                let last = self
                    .active_tab()
                    .map(|tab| tab.slides.len().saturating_sub(1))
                    .unwrap_or(0);
                self.slide_goto(last);
                true
            }
            0x26 => {
                self.presentation_scroll(-72.0);
                true
            }
            0x28 => {
                self.presentation_scroll(72.0);
                true
            }
            0x47 | 0x53 => self.toggle_presentation_spotlight(),
            0x4C => self.toggle_presentation_laser(),
            0x54 => self.toggle_presentation_theme(),
            _ => false,
        }
    }


    /// 点：顶栏的 ‹ / › 按钮或底部圆点（`DeckHit`）。
    /// 命中才算吃掉；没命中返回 false，交给互动块 / 空白收尾。
    /// 点：顶栏的 ‹ / › 按钮或底部圆点（`DeckHit`）。
    /// 命中才算吃掉；没命中返回 false，交给互动块 / 空白收尾。
    pub fn presentation_press(&mut self, x: f32, y: f32) -> bool {
        let (width, height) = self.viewport_size();
        let Some(geometry) = self.presentation_geometry(width, height) else {
            return false;
        };
        if let Some(hit) = geometry.deck.hit(x, y) {
            use crate::ui::doc_lens::DeckHit;
            match hit {
                DeckHit::PrevSlide => {
                    self.slide_step(-1);
                    return true;
                }
                DeckHit::NextSlide => {
                    self.slide_step(1);
                    return true;
                }
                DeckHit::ToggleSpotlight => {
                    self.toggle_presentation_spotlight();
                    return true;
                }
                DeckHit::ToggleLaser => {
                    self.toggle_presentation_laser();
                    return true;
                }
                DeckHit::ToggleTheme => {
                    self.toggle_presentation_theme();
                    return true;
                }
                DeckHit::SlideDot(idx) => {
                    self.slide_goto(idx);
                    return true;
                }
            }
        }
        if let Some(index) = geometry.stage.hit_dot(x, y) {
            self.slide_goto(index);
            return true;
        }
        // 点代码块中的某一行：切换该行聚光灯（与上游 doc_lens 同口径）。
        let Some(index) = self.active else {
            return false;
        };
        let slide_index = self.tabs[index].slide_index;
        let scroll = self.tabs[index].slide_scroll;
        let hit_line = self.tabs[index]
            .slide_docs
            .get(&slide_index)
            .and_then(|doc| {
                presentation_code_lines(doc, geometry.stage.content_rect, scroll)
                    .into_iter()
                    .find(|(_, _, _, line_rect)| line_rect.contains(x, y))
            })
            .map(|(block, line, _, _)| (block, line));
        if let Some((block, line)) = hit_line {
            let tab = &mut self.tabs[index];
            if tab.spotlight_enabled && tab.spotlight_target == Some((block, line)) {
                tab.spotlight_enabled = false;
                tab.spotlight_target = None;
            } else {
                tab.spotlight_enabled = true;
                tab.spotlight_target = Some((block, line));
            }
            self.dirty = true;
            return true;
        }
        false
    }


    /// 当前 slide 舞台的内容矩形（`layout_slide_stage(...).content_rect`）。
    /// 与 `ensure_presentation_frame` / `paint_find_overlay` 同一几何。
    /// 当前 slide 舞台的内容矩形（`layout_slide_stage(...).content_rect`）。
    pub fn presentation_content_rect(&self) -> crate::ui::layout::Rect {
        let (width, height) = self.viewport_size();
        let editor = self.editor_area(width, height);
        let bar = crate::ui::layout::Rect::new(
            editor.left,
            editor.top,
            editor.right,
            editor.top + crate::ui::toolbar::HEIGHT.min(editor.height()),
        );
        let area = crate::ui::layout::Rect::new(editor.left, bar.bottom, editor.right, editor.bottom);
        let total = self.active_tab().map(|tab| tab.slides.len().max(1)).unwrap_or(1);
        let is_cover = self
            .active_tab()
            .and_then(|tab| tab.slides.get(tab.slide_index))
            .is_some_and(|s| s.is_cover);
        crate::ui::doc_lens::layout_slide_stage(area, total, is_cover).content_rect
    }


    /// 当前视图下 (x, y) 的互动块动作（文稿：全视口 + `doc.scroll`；
    /// 演示：`stage.content_rect` + `slide_scroll`）。不 `sync` / 不改状态。
    /// 当前视图下 (x, y) 的互动块动作（文稿：DocPane + tab.scroll；
    /// 演示：`stage.content_rect` + `slide_scroll`）。不 `sync` / 不改状态。
    pub fn embed_action_at(&self, x: f32, y: f32) -> Option<crate::platform_macos::state::EmbedAction> {
        let tab = self.active_tab()?;
        match tab.lens {
            crate::ui::doc_lens::DocLens::Presentation => {
                let doc = tab.slide_docs.get(&tab.slide_index)?;
                doc.embed_action(self.presentation_content_rect(), tab.slide_scroll, x, y)
            }
            crate::ui::doc_lens::DocLens::Manuscript => {
                let (width, height) = self.viewport_size();
                doc_embed_action(&tab.document, self.editor_area(width, height), tab.scroll, x, y)
            }
            crate::ui::doc_lens::DocLens::MindMap => None,
        }
    }


    /// 鼠标按下（文稿 / 演示）：完全照 §2.3 第 7 条的顺序。
    /// - 演示：deck 的 ‹ › / 圆点 → `embed_action` → `slide_doc.embeds.press` → 空白也吃掉。
    /// - 文稿：`embed_action` → `doc.embeds.press` → 没中交给点选行（`Passed`）。
    /// 鼠标按下（文稿 / 演示）：文稿走 DocPane 的互动块；演示走 slide 的 Document。
    pub fn document_pointer_down(&mut self, x: f32, y: f32) -> PointerResult {
        use crate::platform_macos::state::EmbedAction;
        let (width, height) = self.viewport_size();
        let editor = self.editor_area(width, height);
        let lens = self.active_tab().map(|tab| tab.lens);
        let Some(lens) = lens else { return PointerResult::Passed };
        if lens == crate::ui::doc_lens::DocLens::Presentation {
            if self.presentation_press(x, y) {
                self.dirty = true;
                return PointerResult::Consumed;
            }
            if let Some(action) = self.embed_action_at(x, y) {
                match action {
                    EmbedAction::Source(range) => return PointerResult::Source(range),
                    EmbedAction::Select(_) => {}
                    EmbedAction::Run(key, html) => {
                        if let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                            if let Some(doc) = tab.slide_docs.get(&tab.slide_index) {
                                doc.embeds.activate(
                                    key,
                                    mochi_i18n::text("app.document.html_demo"),
                                    &html,
                                );
                            }
                        }
                        self.dirty = true;
                    }
                }
                return PointerResult::Consumed;
            }
            let pressed = self
                .active
                .and_then(|i| self.tabs.get_mut(i))
                .is_some_and(|tab| {
                    tab.slide_docs
                        .get(&tab.slide_index)
                        .is_some_and(|doc| doc.embeds.press(x, y))
                });
            if pressed {
                self.dirty = true;
            }
            // 演示态：点空白也吃掉，不落到文稿选区。
            return PointerResult::Consumed;
        }
        if lens == crate::ui::doc_lens::DocLens::Manuscript {
            // DocPane 的互动块（```mochi-interactive```）优先于正文光标。
            let mut source_range = None;
            let mut consumed = false;
            let mut run = None;
            let mut pressed_embed = false;
            if let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                if let Some(action) = tab.pane.embed_action(editor, tab.scroll, x, y) {
                    consumed = true;
                    match action {
                        crate::view::EmbedAction::Source(range) => source_range = Some(range),
                        crate::view::EmbedAction::Select(_) => {}
                        crate::view::EmbedAction::Run(key, html) => run = Some((key, html)),
                    }
                } else if tab.pane.embeds.press(x, y) {
                    pressed_embed = true;
                }
            }
            if let Some((key, html)) = run {
                if let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    tab.pane.run_embed(key, &html);
                }
            }
            if let Some(range) = source_range {
                return PointerResult::Source(range);
            }
            if consumed || pressed_embed {
                self.dirty = true;
                return PointerResult::Consumed;
            }
        }
        PointerResult::Passed
    }


    /// 演示：把滚轮先给当前 slide 的互动块（单位 notches = delta/90）。
    /// 演示：把滚轮先给当前 slide 的互动块（单位 notches = delta/90）。
    pub fn slide_wheel(&mut self, x: f32, y: f32, notches: f32) -> bool {
        let handled = self
            .active
            .and_then(|i| self.tabs.get_mut(i))
            .is_some_and(|tab| {
                tab.slide_docs
                    .get(&tab.slide_index)
                    .is_some_and(|doc| doc.embeds.wheel(x, y, notches))
            });
        if handled {
            self.dirty = true;
        }
        handled
    }


    /// C-008 (#35)：文稿（Manuscript）的互动块 key_down —— 在 IME 之后、正文编辑之前。
    pub fn manuscript_embed_key(&mut self, vk: u16, shift: bool) -> bool {
        let handled = self.main_view == tabs::MainView::Editor
            && self.interactive_page.is_none()
            && self
                .active
                .and_then(|index| self.tabs.get_mut(index))
                .is_some_and(|tab| {
                    tab.lens == crate::ui::doc_lens::DocLens::Manuscript
                        && tab.pane.embeds.key_down(vk, shift)
                });
        if handled {
            self.dirty = true;
        }
        handled
    }

    /// 演示：`presentation_key` 没吃之后，把普通键给当前 slide 的互动块。
    /// 演示：`presentation_key` 没吃之后，把普通键给当前 slide 的互动块。
    pub fn slide_embed_key(&mut self, vk: u16, shift: bool) -> bool {
        let handled = self
            .active
            .and_then(|i| self.tabs.get_mut(i))
            .is_some_and(|tab| {
                tab.slide_docs
                    .get(&tab.slide_index)
                    .is_some_and(|doc| doc.embeds.key_down(vk, shift))
            });
        if handled {
            self.dirty = true;
        }
        handled
    }


    /// 演示 / 文稿的拖拽与抬手：演示给当前 slide，文稿给 session.document。
    /// 演示 / 文稿的拖拽与抬手：演示给当前 slide，文稿给当前 tab 的 DocPane。
    pub fn document_pointer_drag(&mut self, x: f32, y: f32) -> bool {
        let handled = {
            let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) else {
                return false;
            };
            match tab.lens {
                crate::ui::doc_lens::DocLens::Presentation => tab
                    .slide_docs
                    .get(&tab.slide_index)
                    .is_some_and(|doc| doc.embeds.drag_to(x, y)),
                crate::ui::doc_lens::DocLens::Manuscript => tab.pane.embeds.drag_to(x, y),
                crate::ui::doc_lens::DocLens::MindMap => false,
            }
        };
        if handled {
            self.dirty = true;
        }
        handled
    }


    pub fn document_pointer_release(&mut self, x: f32, y: f32) -> bool {
        let handled = {
            let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) else {
                return false;
            };
            match tab.lens {
                crate::ui::doc_lens::DocLens::Presentation => tab
                    .slide_docs
                    .get(&tab.slide_index)
                    .is_some_and(|doc| doc.embeds.release(Some((x, y)))),
                crate::ui::doc_lens::DocLens::Manuscript => {
                    tab.pane.embeds.release(Some((x, y)))
                }
                crate::ui::doc_lens::DocLens::MindMap => false,
            }
        };
        if handled {
            self.dirty = true;
        }
        handled
    }


    /// 演示模式的一帧：doc_lens 顶栏/舞台 → 当前 slides[index] 的 markdown 排版 → Skia。
        /// 演示模式的一帧：chrome + doc_lens 顶栏/舞台 → 当前 slides[index] 的 markdown 排版 → Skia。
    fn ensure_presentation_frame(&mut self, width: f32, height: f32, scale: f32) -> bool {
        if self.frame_is_fresh(width, height, scale) {
            return true;
        }
        let Some(index) = self.active else {
            self.frame = None;
            return false;
        };
        if self
            .tabs
            .get(index)
            .is_none_or(|tab| tab.slides.is_empty())
        {
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.lens = crate::ui::doc_lens::DocLens::Manuscript;
            }
            return self.ensure_manuscript_frame(width, height, scale);
        }
        let started = Instant::now();
        let cs = self.chrome_state();
        let chrome = self.build_chrome(width, height);
        let palette = crate::ui::theme::configured_palette(cs.dark);
        let presentation_theme = self.tabs[index].presentation_theme;
        let spotlight_enabled = self.tabs[index].spotlight_enabled;
        let spotlight_target = self.tabs[index].spotlight_target;
        let laser_enabled = self.tabs[index].laser_enabled;
        let zen = crate::ui::doc_lens::resolve_zen_colors(
            &palette,
            presentation_theme,
        );
        let editor = chrome.tree.rect(chrome.editor);
        let bar = crate::ui::layout::Rect::new(
            editor.left,
            editor.top,
            editor.right,
            editor.top + crate::ui::toolbar::HEIGHT.min(editor.height()),
        );
        let area = crate::ui::layout::Rect::new(
            editor.left,
            bar.bottom,
            editor.right,
            editor.bottom,
        );
        if self.tabs[index].slide_index >= self.tabs[index].slides.len() {
            self.tabs[index].slide_index = 0;
        }
        let slide_index = self.tabs[index].slide_index;
        let total = self.tabs[index].slides.len().max(1);
        let is_cover = self.tabs[index]
            .slides
            .get(slide_index)
            .is_some_and(|s| s.is_cover);
        let slide_title = self.tabs[index]
            .slides
            .get(slide_index)
            .map(|s| s.title.clone())
            .unwrap_or_default();
        let slide_markdown = self.tabs[index]
            .slides
            .get(slide_index)
            .map(|s| s.markdown.clone())
            .unwrap_or_default();
        let path = self.tabs[index].path.clone();
        let stage = crate::ui::doc_lens::layout_slide_stage(area, total, is_cover);
        let deck = crate::ui::doc_lens::layout_deck_topbar(bar, editor.width() - 12.0, zen.is_inkstone);
        let content_w = stage.content_rect.width().max(1.0);
        let need_build = self.tabs[index]
            .slide_docs
            .get(&slide_index)
            .is_none_or(|doc| (doc.layout_width - content_w).abs() > 0.4);
        if need_build {
            let doc = crate::platform_macos::state::Document::from_source(
                &self.session.backend,
                &path,
                slide_markdown,
                content_w,
            );
            self.tabs[index].slide_docs.insert(slide_index, doc);
        }
        let max_scroll = self.tabs[index]
            .slide_docs
            .get(&slide_index)
            .map(|doc| doc.max_scroll(stage.content_rect.height()))
            .unwrap_or(0.0);
        if self.tabs[index].slide_scroll > max_scroll {
            self.tabs[index].slide_scroll = max_scroll;
        }
        let slide_scroll = self.tabs[index].slide_scroll;

        let mut list = DrawList::new();
        self.paint_chrome_panels(&mut list, &cs, &chrome, width, height);
        crate::ui::doc_lens::paint_deck_topbar(
            &mut list,
            bar,
            &deck,
            slide_index,
            total,
            &slide_title,
            spotlight_enabled,
            laser_enabled,
            self.deck_hover,
            &zen,
        );
        crate::ui::doc_lens::paint_slide_backdrop_and_sheet(
            &mut list,
            &stage,
            slide_index,
            total,
            &zen,
        );
        let code_lines = if spotlight_enabled {
            self.tabs[index]
                .slide_docs
                .get(&slide_index)
                .map(|doc| presentation_code_lines(doc, stage.content_rect, slide_scroll))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if let Some(doc) = self.tabs[index].slide_docs.get(&slide_index) {
            list.push_clip(stage.content_rect);
            let backgrounds = doc.background_index();
            crate::ui::document::paint_in_indexed(
                &mut list,
                stage.content_rect,
                &doc.layout,
                slide_scroll,
                doc.path.parent(),
                &zen.palette,
                &backgrounds,
                None,
            );
            // 演示页的互动块：与文稿同一条 `paint_embeds` 管线（auto_activate → header →
            // 源码 / 选中按钮 → body）。scroll 必须是 slide_scroll。
            doc.paint_embeds(&mut list, stage.content_rect, slide_scroll);
            list.pop_clip();
        }
        if spotlight_enabled {
            crate::ui::doc_lens::paint_code_spotlight(
                &mut list,
                stage.content_rect,
                &code_lines,
                spotlight_target,
                &zen,
            );
        }
        let now = Instant::now();
        let trail_points: Vec<(f32, f32, f32)> = self.tabs[index]
            .laser_trail
            .iter()
            .filter_map(|&(x, y, at)| {
                let age = now.saturating_duration_since(at).as_secs_f32();
                if age > PRESENTATION_LASER_LIFE.as_secs_f32() {
                    None
                } else {
                    Some((
                        x,
                        y,
                        (1.0 - age / PRESENTATION_LASER_LIFE.as_secs_f32())
                            .clamp(0.0, 1.0),
                    ))
                }
            })
            .collect();
        let head = if laser_enabled {
            self.pointer_pos
                .filter(|&(px, py)| stage.stage_rect.contains(px, py))
        } else {
            None
        };
        if !trail_points.is_empty() || head.is_some() {
            crate::ui::doc_lens::paint_laser_pointer(
                &mut list,
                stage.stage_rect,
                &trail_points,
                head,
                zen.seal_red,
            );
        }
        if let Some(tab) = self.active_tab().filter(|tab| tab.conflict) {
            crate::platform_macos::conflict_bar::paint(
                &mut list,
                editor,
                self.conflict_hover,
                tab.conflict_error.as_deref(),
                &palette,
            );
        }
        self.paint_command_overlay(&mut list, width, height);
        let ok = self.finish_frame(list, width, height, scale, started);
        if ok {
            if let Some(doc) = self.tabs[index].slide_docs.get(&slide_index) {
                doc.embeds.end_frame();
            }
        }
        ok
    }


    /// 导图模式的一帧：`markdown_to_mindmap` → `mindmap_view::{layout,paint}` → Skia。
        /// 导图模式的一帧：chrome + `markdown_to_mindmap` → `mindmap_view::{layout,paint}` → Skia。
    fn ensure_mindmap_frame(&mut self, width: f32, height: f32, scale: f32) -> bool {
        if self.frame_is_fresh(width, height, scale) {
            return true;
        }
        let started = Instant::now();
        let cs = self.chrome_state();
        let chrome = self.build_chrome(width, height);
        let palette = crate::ui::theme::configured_palette(cs.dark);
        let editor = chrome.tree.rect(chrome.editor);
        let mut list = DrawList::new();
        self.paint_chrome_panels(&mut list, &cs, &chrome, width, height);
        if let Some(index) = self.active {
            if let Some(state) = self.tabs[index].mindmap.as_mut() {
                state.prepare_view(editor);
                let layout = crate::ui::mindmap_view::layout(state, editor);
                crate::ui::mindmap_view::paint(
                    &mut list,
                    editor,
                    state,
                    &layout,
                    None,
                    &palette,
                );
            }
        }
        if let Some(tab) = self.active_tab().filter(|tab| tab.conflict) {
            crate::platform_macos::conflict_bar::paint(
                &mut list,
                editor,
                self.conflict_hover,
                tab.conflict_error.as_deref(),
                &palette,
            );
        }
        self.paint_command_overlay(&mut list, width, height);
        self.finish_frame(list, width, height, scale, started)
    }


    /// 互动页的一帧：`State::paint` → DrawList（含 `DrawCmd::Canvas`）→ Skia → CGImage。
    fn ensure_interactive_frame(&mut self, width: f32, height: f32, scale: f32) -> bool {
        let stale = self.dirty
            || match &self.frame {
                Some(frame) => {
                    frame.logical_width != width
                        || frame.logical_height != height
                        || (frame.scale - scale).abs() > 0.001
                }
                None => true,
            };
        if !stale {
            return true;
        }
        let started = Instant::now();
        let palette = crate::ui::theme::tokens().palette(false);
        let area = crate::ui::layout::Rect::new(0.0, 0.0, width.max(1.0), height.max(1.0));
        let mut list = crate::ui::draw::DrawList::new();
        if let Some(page) = &self.interactive_page {
            page.paint(&mut list, area, self.interactive_hover, &palette);
        }
        let interactive_hits = self.interactive_find_rects(area);
        if self.interactive_find.active {
            let current = self.interactive_find.current;
            for (index, rect) in interactive_hits.iter().enumerate() {
                if current == Some(index) {
                    list.rect_alpha(*rect, 0xF59E0B, 0.70);
                    list.rounded_border(*rect, 2.0, 0xB45309);
                } else {
                    list.rect_alpha(*rect, 0xFDE68A, 0.46);
                }
            }
            paint_interactive_find_bar(
                &mut list,
                area,
                &self.interactive_find,
                interactive_hits.len(),
            );
        }
        let width_px = (width * scale).round().max(1.0) as u32;
        let height_px = (height * scale).round().max(1.0) as u32;
        if !self.session.backend.list_is_balanced(&list) {
            eprintln!("[inkcove] interactive frame: 绘制指令的裁剪栈没有配平");
            return false;
        }
        match self
            .session
            .backend
            .replay_to_rgba(&list, width_px, height_px, scale, false)
        {
            Ok(bytes) => {
                let Some(image) = make_cg_image(bytes, width_px, height_px) else {
                    eprintln!("[inkcove] CGImage 创建失败");
                    return false;
                };
                self.last_frame_ms = started.elapsed().as_secs_f64() * 1000.0;
                self.frame_count += 1;
                self.frame = Some(FrameImage {
                    image,
                    width_px,
                    height_px,
                    logical_width: width,
                    logical_height: height,
                    scale,
                });
                self.dirty = false;
                eprintln!(
                    "[inkcove] frame #{} {:.1}ms {}x{} @{}x",
                    self.frame_count, self.last_frame_ms, width, height, scale
                );
                true
            }
            Err(error) => {
                eprintln!("[inkcove] interactive frame failed: {error:#}");
                self.frame = None;
                false
            }
        }
    }

    fn interactive_area(&self) -> crate::ui::layout::Rect {
        let (width, height) = self.viewport_size();
        crate::ui::layout::Rect::new(0.0, 0.0, width, height)
    }

    /// 独立互动页的按下：`State::layout_entries` 里找命中，交给 `State::press`。
    pub fn interactive_press(&mut self, x: f32, y: f32) -> bool {
        let area = self.interactive_area();
        let Some(page) = self.interactive_page.as_ref() else {
            return false;
        };
        let (entries, _, _) = page.layout_entries(area);
        let hit = entries
            .into_iter()
            .rev()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, hit)| hit);
        let Some(hit) = hit else {
            return false;
        };
        if hit == crate::ui::interactive::Hit::OpenExternal {
            let _ = std::process::Command::new("open").arg(page.path()).spawn();
            return true;
        }
        self.interactive_hover = Some(hit);
        if page.press(hit, x, y) {
            self.dirty = true;
        }
        true
    }

    pub fn interactive_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(page) = self.interactive_page.as_ref() else {
            return false;
        };
        if page.drag_to(x, y) {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn interactive_release(&mut self, x: f32, y: f32) -> bool {
        let Some(page) = self.interactive_page.as_ref() else {
            return false;
        };
        if page.release(Some((x, y))) {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn interactive_hover_at(&mut self, x: f32, y: f32) -> bool {
        let area = self.interactive_area();
        let Some(page) = self.interactive_page.as_ref() else {
            return false;
        };
        let (entries, _, _) = page.layout_entries(area);
        let hit = entries
            .into_iter()
            .rev()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, hit)| hit);
        let changed = self.interactive_hover != hit;
        self.interactive_hover = hit;
        if page.hover(x, y) {
            self.dirty = true;
            return true;
        }
        if changed {
            self.dirty = true;
            return true;
        }
        false
    }

    /// 互动页键盘：macOS keyCode → Windows VK（`ui::interactive::key_name` 用的那套）。
    pub fn interactive_key(&mut self, vk: u16, shift: bool) -> bool {
        let Some(page) = self.interactive_page.as_ref() else {
            return false;
        };
        if page.key_down(vk, shift) {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    /// 互动页滚动（notches，正 = 向上）；返回是否有变化（简单视为有）。
    pub fn interactive_wheel(&mut self, notches: f32) -> bool {
        let Some(page) = self.interactive_page.as_ref() else {
            return false;
        };
        page.scroll_by(notches);
        self.dirty = true;
        true
    }

    /// 滚动增量（像素，正 = 向下）。返回是否有变化。
    /// 滚动增量（像素，正 = 向下）。返回是否有变化。
    pub fn scroll_by(&mut self, delta: f32) -> bool {
        if self.main_view != MainView::Editor {
            if self.main_view == MainView::Home {
                let max = self.home_max_scroll();
                let next = (self.home_scroll + delta).clamp(0.0, max.max(0.0));
                if (next - self.home_scroll).abs() < 0.01 {
                    return false;
                }
                self.home_scroll = next;
                self.dirty = true;
                return true;
            }
            return false;
        }
        if self.interactive_page.is_some() {
            // scroll_by：正 = 向下（offset 增大）；State::scroll_by 的正 notches = 向上 → 取负。
            return self.interactive_wheel(-delta / 90.0);
        }
        let Some(lens) = self.active_tab().map(|tab| tab.lens) else {
            return false;
        };
        if lens == crate::ui::doc_lens::DocLens::Presentation {
            return self.presentation_scroll(delta);
        }
        if lens == crate::ui::doc_lens::DocLens::MindMap {
            return false;
        }
        let (width, height) = self.viewport_size();
        let editor = self.editor_area(width, height);
        let Some(index) = self.active else { return false };
        let changed = {
            let tab = &mut self.tabs[index];
            let max = tab.pane.max_scroll(editor).max(0.0);
            let next = (tab.scroll + delta).clamp(0.0, max);
            if (next - tab.scroll).abs() < 0.01 {
                false
            } else {
                tab.scroll = next;
                true
            }
        };
        if changed {
            self.dirty = true;
        }
        changed
    }

    /// Home 仪表盘的最大滚动量。
    pub fn home_max_scroll(&self) -> f32 {
        let Some(snapshot) = self.home_snapshot.as_ref() else {
            return 0.0;
        };
        let (width, height) = self.viewport_size();
        let area = self.editor_area(width, height);
        let layout = crate::ui::home::layout_with_dashboard(
            Some(&snapshot.analytics),
            &snapshot.dashboard,
            area,
        );
        crate::ui::home::max_scroll(&layout, area).max(0.0)
    }

    /// 把光标滚进可见区（DocPane::caret_rect）；编辑 / 光标移动后调。
    pub fn scroll_caret_into_view(&mut self) {
        let (width, height) = self.viewport_size();
        let area = self.editor_area(width, height);
        let Some(index) = self.active else { return };
        if self.tabs.get(index).is_none_or(|tab| tab.lens != crate::ui::doc_lens::DocLens::Manuscript) {
            return;
        }
        let tab = &mut self.tabs[index];
        let Some(caret) = tab.pane.caret_rect(area, &tab.buffer, tab.scroll) else {
            return;
        };
        let mut scroll = tab.scroll;
        if caret.top < area.top {
            scroll -= area.top - caret.top;
        } else if caret.bottom > area.bottom {
            scroll += caret.bottom - area.bottom;
        }
        let max = tab.pane.max_scroll(area).max(0.0);
        tab.scroll = scroll.clamp(0.0, max);
        self.dirty = true;
    }


    /// 只改状态，返回是否有变化。**不要**在 `with_runtime` 闭包里调 `request_redraw`
    /// （它会再次 `borrow_mut` 全局 `RUNTIME`，导致 RefCell already borrowed）。
    /// 重画请求由调用方在闭包外发。
    pub fn scroll_lines(&mut self, lines: f32) -> bool {
        self.scroll_by(lines * 40.0)
    }

    pub fn scroll_pages(&mut self, pages: f32) -> bool {
        let (_, height) = self.viewport_size();
        self.scroll_by(pages * height * 0.9)
    }

    /// 查找的目标：演示模式（lens=Presentation）用当前 slide 的临时 Document + slide_scroll；
    /// 否则用 session.document。返回 (doc, scroll, max_scroll)。
        fn find_target(&self) -> Option<(&crate::platform_macos::state::Document, f32, f32)> {
        None
    }


        fn find_apply(&mut self, _y: f32, _max: f32) {}


    /// 上一个命中（`↑`，Enter 锚定后启用）：按 `find_matches` 逆序轮转。
    /// 上一个命中（文稿：buffer 文本里的出现位置）。按 `find_ranges` 逆序轮转。
    pub fn find_prev(&mut self) -> bool {
        self.find_step(false)
    }


    /// 下一个命中：按 `find_matches` 的顺序轮转（回车/⌘G）；首次从当前滚动位置往后找。
    /// 下一个命中（文稿：buffer 文本里的出现位置）；按顺序轮转。
    pub fn find_next(&mut self) -> bool {
        self.find_step(true)
    }

    // ---------------------------------------------------------------
    // C-007：帧辅助 + 三态 / 文稿编辑帧
    // ---------------------------------------------------------------

    fn frame_is_fresh(&self, width: f32, height: f32, scale: f32) -> bool {
        !self.dirty
            && self.frame.as_ref().is_some_and(|frame| {
                frame.logical_width == width
                    && frame.logical_height == height
                    && (frame.scale - scale).abs() <= 0.001
            })
    }

    /// C-008：命令面板 overlay（画在所有底层帧之上；不改 MainView）。
    fn paint_command_overlay(&mut self, list: &mut DrawList, width: f32, height: f32) {
        if self.command.is_none() {
            return;
        }
        let viewport = crate::ui::layout::Rect::from_size(0.0, 0.0, width, height);
        let p = crate::ui::theme::configured_palette(self.chrome_state().dark);
        let layout = {
            let Some(state) = self.command.as_ref() else {
                return;
            };
            crate::ui::command::layout(viewport, state)
        };
        if let Some(state) = self.command.as_mut() {
            crate::ui::command::paint(list, viewport, &layout, state, &p);
        }
    }

    fn finish_frame(
        &mut self,
        list: DrawList,
        width: f32,
        height: f32,
        scale: f32,
        started: Instant,
    ) -> bool {
        let width_px = (width * scale).round().max(1.0) as u32;
        let height_px = (height * scale).round().max(1.0) as u32;
        if !self.session.backend.list_is_balanced(&list) {
            eprintln!("[inkcove] frame: 绘制指令的裁剪栈没有配平");
            return false;
        }
        match self
            .session
            .backend
            .replay_to_rgba(&list, width_px, height_px, scale, false)
        {
            Ok(bytes) => {
                let Some(image) = make_cg_image(bytes, width_px, height_px) else {
                    eprintln!("[inkcove] CGImage 创建失败");
                    return false;
                };
                self.last_frame_ms = started.elapsed().as_secs_f64() * 1000.0;
                self.frame_count += 1;
                self.frame = Some(FrameImage {
                    image,
                    width_px,
                    height_px,
                    logical_width: width,
                    logical_height: height,
                    scale,
                });
                self.dirty = false;
                eprintln!(
                    "[inkcove] frame #{} {:.1}ms {}x{} @{}x",
                    self.frame_count, self.last_frame_ms, width, height, scale
                );
                true
            }
            Err(error) => {
                eprintln!("[inkcove] frame failed: {error:#}");
                self.frame = None;
                false
            }
        }
    }

    /// 画 chrome 框架 + 各面板内容（nav / sidebar / tab bar / right outline / status bar）。
    /// chrome 自带 32pt 自绘 title_bar 行；用 viewport 裁剪把它挡在可见区之外。
    fn paint_chrome_panels(
        &mut self,
        list: &mut DrawList,
        cs: &crate::ui::chrome::ChromeState,
        chrome: &crate::ui::chrome::Chrome,
        width: f32,
        height: f32,
    ) {
        let p = crate::ui::theme::configured_palette(cs.dark);
        let viewport = crate::ui::layout::Rect::from_size(0.0, 0.0, width, height);
        list.push_clip(viewport);
        chrome.paint(cs, list);
        list.pop_clip();

        // ── 导航轨 ──
        let nav_area = chrome.tree.rect(chrome.navigation);
        if !nav_area.is_empty() {
            let parts = self.nav_parts();
            let model = self.nav_model(&parts);
            let layout =
                crate::ui::navigation::layout(&model, nav_area, self.nav_scroll);
            crate::ui::navigation::paint(
                list,
                nav_area,
                &model,
                &layout,
                self.nav_scroll,
                &p,
            );
        }

        // ── 侧栏文件树 ──
        if !chrome.tree.is_hidden(chrome.sidebar) {
            let area = chrome.tree.rect(chrome.sidebar);
            self.paint_sidebar(list, area, &p);
        }

        // ── 标签条 ──
        if !chrome.tree.is_hidden(chrome.tab_bar) {
            let area = chrome.tree.rect(chrome.tab_bar);
            self.paint_tab_bar(list, area, &p);
        }

        // ── 右侧栏内容（Outline） ──
        if !chrome.tree.is_hidden(chrome.right_sidebar) {
            let area = chrome.tree.rect(chrome.right_sidebar_body);
            self.paint_right_sidebar_body(list, area, &p);
        }

        // ── 状态栏（字数 / 字符数；chrome 自己画 state.status_text 的「已保存 / 有改动」） ──
        if !chrome.tree.is_hidden(chrome.status_bar) {
            let area = chrome.tree.rect(chrome.status_bar);
            // 字数 / 字符数放进 chrome.state.status_text（左对齐、不重叠）；
            // `ui::status_bar` 仍画状态栏（AI、资源=None、关闭开关），保持原 UI 组件。
            crate::ui::status_bar::paint(list, area, None, None, None, false, &p);
        }
    }

    fn paint_sidebar(
        &self,
        list: &mut DrawList,
        area: crate::ui::layout::Rect,
        p: &crate::ui::theme::Palette,
    ) {
        let rows = self.sidebar_rows();
        let title = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let model = self.sidebar_model(&title, &rows, &self.sidebar_search);
        let layout = crate::ui::sidebar::layout(&model, area, self.sidebar_scroll);
        crate::ui::sidebar::paint(list, area, &model, &layout, p);
    }

    fn paint_tab_bar(
        &self,
        list: &mut DrawList,
        area: crate::ui::layout::Rect,
        p: &crate::ui::theme::Palette,
    ) {
        let tabs: Vec<crate::ui::tab_bar::Tab> = self
            .tabs
            .iter()
            .map(|tab| crate::ui::tab_bar::Tab {
                title: tab.title(),
                dirty: tab.buffer.dirty(),
                pinned: false,
                favorite: false,
                preview: false,
            })
            .collect();
        crate::ui::tab_bar::paint(list, area, &tabs, self.active, false, p);
        crate::ui::tab_bar::paint_new_tab_button(list, area, false, p);
    }

    fn paint_right_sidebar_body(
        &self,
        list: &mut DrawList,
        area: crate::ui::layout::Rect,
        p: &crate::ui::theme::Palette,
    ) {
        let (headings, active) = match self.active_tab() {
            Some(tab) => {
                let headings = tab.pane.headings();
                let active = crate::ui::outline::active_at(headings, tab.scroll);
                (headings, active)
            }
            None => (&[][..], None),
        };
        crate::ui::outline::paint(list, area, headings, active, 0, p);
    }

    /// 欢迎页帧（`ui::welcome::paint`，整窗）。
    fn ensure_welcome_frame(&mut self, width: f32, height: f32, scale: f32) -> bool {
        if self.frame_is_fresh(width, height, scale) {
            return true;
        }
        let started = Instant::now();
        let palette = crate::ui::theme::configured_palette(self.dark);
        let area = crate::ui::layout::Rect::from_size(0.0, 0.0, width, height);
        let mut list = DrawList::new();
        list.rect(area, palette.background);
        let recent = self.recent_items();
        let model = crate::ui::welcome::WelcomeModel {
            recent: &recent,
            agents: &self.welcome_agents,
            dark: self.dark,
            hover: self.welcome_hover,
        };
        let _layout = crate::ui::welcome::paint(&mut list, area, &model, &palette);
        self.paint_command_overlay(&mut list, width, height);
        self.finish_frame(list, width, height, scale, started)
    }

    /// Home 首页仪表盘帧：chrome（nav 展开；左侧栏 / 标签条 / 状态栏按规则隐藏）＋ `ui::home`。
    fn ensure_home_frame(&mut self, width: f32, height: f32, scale: f32) -> bool {
        if self.frame_is_fresh(width, height, scale) {
            return true;
        }
        let started = Instant::now();
        let cs = self.chrome_state();
        let chrome = self.build_chrome(width, height);
        let p = crate::ui::theme::configured_palette(cs.dark);
        let mut list = DrawList::new();
        self.paint_chrome_panels(&mut list, &cs, &chrome, width, height);
        let area = chrome.tree.rect(chrome.editor);
        if self.home_snapshot.is_none() {
            self.rebuild_home_snapshot();
        }
        if let Some(snapshot) = self.home_snapshot.as_ref() {
            let layout = crate::ui::home::layout_with_dashboard(
                Some(&snapshot.analytics),
                &snapshot.dashboard,
                area,
            );
            let max = crate::ui::home::max_scroll(&layout, area).max(0.0);
            let scroll = self.home_scroll.clamp(0.0, max);
            crate::ui::home::paint_interactive(
                &mut list,
                area,
                &layout,
                scroll,
                &p,
                self.home_hover,
                None,
                None,
            );
            // C-008：没有 macOS 页面 / 做不了的按钮 → 置灰（背景色蒙一层，不可点也不亮 hover）。
            for (action, rect) in layout.action_rects(scroll) {
                if crate::platform_macos::actions::home_action_disabled(&action) {
                    list.rounded_rect_alpha(rect, 10.0, p.background, 0.55);
                }
            }
            self.home_scroll = scroll;
        }
        self.paint_command_overlay(&mut list, width, height);
        self.finish_frame(list, width, height, scale, started)
    }

    /// C-008：独立页帧（chrome nav 保留；主区 = pages 的最小页）。
    fn ensure_page_frame(
        &mut self,
        page: tabs::PageKind,
        width: f32,
        height: f32,
        scale: f32,
    ) -> bool {
        if self.frame_is_fresh(width, height, scale) {
            return true;
        }
        let started = Instant::now();
        let cs = self.chrome_state();
        let chrome = self.build_chrome(width, height);
        let p = crate::ui::theme::configured_palette(cs.dark);
        let mut list = DrawList::new();
        self.paint_chrome_panels(&mut list, &cs, &chrome, width, height);
        let area = chrome.tree.rect(chrome.editor);
        if page == tabs::PageKind::Graph {
            // Keep the same real Back target as the other standalone pages;
            // the graph gets the rest of the content area below the header.
            use crate::ui::draw::{Align, TextStyle};
            use crate::ui::layout::Rect;
            let header = Rect::new(area.left, area.top, area.right, area.top + 64.0);
            let graph_area = Rect::new(area.left, area.top + 64.0, area.right, area.bottom);
            list.rect(area, p.background);
            list.rect(header, p.surface);
            list.border_bottom(header, p.border);
            let back = crate::platform_macos::pages::back_rect(area);
            list.rounded_rect(back, 6.0, p.surface_elevated);
            list.text_aligned(
                back,
                "← 返回".to_owned(),
                TextStyle::Label,
                p.foreground,
                Align::Center,
            );
            list.text(
                Rect::new(area.left + 128.0, area.top + 18.0, area.right, area.top + 54.0),
                page.title(),
                TextStyle::Title,
                p.foreground,
            );
            self.refresh_workspace_graph(false);
            crate::ui::workspace_graph::paint(
                &mut list,
                graph_area,
                &mut self.workspace_graph,
                &p,
            );
        } else {
            crate::platform_macos::pages::paint(self, page, &mut list, area, &p);
        }
        self.paint_command_overlay(&mut list, width, height);
        self.finish_frame(list, width, height, scale, started)
    }

    /// 文稿编辑帧：`view::DocPane::ensure_buffer` → paint → paint_overlay（+ 查找条）。
    fn ensure_manuscript_frame(&mut self, width: f32, height: f32, scale: f32) -> bool {
        if self.frame_is_fresh(width, height, scale) {
            return true;
        }
        let Some(index) = self.active else {
            self.frame = None;
            return false;
        };
        if self.tabs.get(index).is_none() {
            self.frame = None;
            return false;
        }
        let started = Instant::now();
        let cs = self.chrome_state();
        let chrome = self.build_chrome(width, height);
        let editor = chrome.tree.rect(chrome.editor);
        let p = crate::ui::theme::configured_palette(cs.dark);
        let editing_title = self.title_edit.is_some();

        // 先保证当前 buffer 的排版是新的（大纲 / 光标几何都要读 `pane.headings()`）。
        {
            let tab = &mut self.tabs[index];
            tab.pane.hide_title(editing_title);
            if tab.buffer.composition().is_some() {
                let (shown, _) = tab.buffer.display_text();
                let cursor = tab.buffer.display_cursor();
                tab.pane
                    .ensure(editor, Some(index), Some(shown.as_ref()), Some(cursor));
            } else {
                tab.pane
                    .ensure_buffer(editor, Some(index), &tab.buffer, Some(tab.buffer.cursor()));
            }
            let max = tab.pane.max_scroll(editor).max(0.0);
            tab.scroll = tab.scroll.clamp(0.0, max);
        }

        let mut list = DrawList::new();
        self.paint_chrome_panels(&mut list, &cs, &chrome, width, height);

        let mut title_edit = self.title_edit.take();
        {
            let tab = &mut self.tabs[index];
            let scroll = tab.scroll;
            tab.pane.paint(&mut list, editor, scroll, &p);
            tab.pane
                .paint_overlay(&mut list, editor, &tab.buffer, scroll, true, true, &p);
            if let Some(edit) = title_edit.as_mut() {
                let title_rect = tab.pane.title_rect(editor, scroll);
                edit.field.paint(
                    &mut list,
                    title_rect,
                    true,
                    &p,
                    crate::ui::widgets::FieldLook::bare(),
                );
                if !edit.error.is_empty() {
                    list.text(
                        crate::ui::layout::Rect::new(
                            title_rect.left,
                            title_rect.bottom + 2.0,
                            title_rect.right,
                            title_rect.bottom + 22.0,
                        ),
                        edit.error.clone(),
                        crate::ui::draw::TextStyle::Caption,
                        p.danger,
                    );
                }
            }
            if tab.find.active {
                paint_manuscript_find_bar(&mut list, editor, &tab.find);
            }
            tab.pane.embeds.end_frame();
        }
        self.title_edit = title_edit;
        if let Some(tab) = self.active_tab().filter(|tab| tab.conflict) {
            crate::platform_macos::conflict_bar::paint(
                &mut list,
                editor,
                self.conflict_hover,
                tab.conflict_error.as_deref(),
                &p,
            );
        }
        self.paint_command_overlay(&mut list, width, height);
        self.finish_frame(list, width, height, scale, started)
    }

    /// #22 查找条（文稿编辑用）：在编辑器区域顶端画一行 34pt 的查询条。
    fn _find_bar_unused(&self) {}

    /// 文稿（DocPane）的查找步进：在 `buffer.text()` 里找所有出现位置，
    /// 选中当前命中并滚动到光标；返回是否定位到。
    fn find_step(&mut self, forward: bool) -> bool {
        if self.main_view == MainView::Editor && self.interactive_page.is_some() {
            return self.interactive_find_step(forward);
        }
        let Some(index) = self.active else { return false };
        if self.tabs[index].lens != crate::ui::doc_lens::DocLens::Manuscript {
            return false;
        }
        let query = self.tabs[index].find.query.clone();
        let current = self.tabs[index].find.current;
        let ranges = find_ranges(self.tabs[index].buffer.text(), &query);
        if ranges.is_empty() {
            self.tabs[index].find.current = None;
            self.dirty = true;
            return false;
        }
        let next = match current {
            Some(c) if forward && c + 1 < ranges.len() => c + 1,
            Some(c) if !forward && c > 0 => c - 1,
            Some(_) if forward => 0,
            Some(_) => ranges.len() - 1,
            None if forward => 0,
            None => ranges.len() - 1,
        };
        let (start, end) = ranges[next];
        {
            let tab = &mut self.tabs[index];
            tab.find.current = Some(next);
            tab.buffer.cancel_composition();
            tab.find.marked.clear();
            tab.buffer.set_cursor(start, false);
            tab.buffer.set_cursor(end, true);
        }
        self.scroll_caret_into_view();
        self.dirty = true;
        true
    }

    /// C-009 #37：独立互动页当前可见文字段的命中矩形，按绘制顺序每处出现一项。
    fn interactive_find_rects(&self, area: crate::ui::layout::Rect) -> Vec<crate::ui::layout::Rect> {
        let Some(page) = self.interactive_page.as_ref() else {
            return Vec::new();
        };
        let query = self.interactive_find.query.as_str();
        if query.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for (rect, text) in page.text_runs(area) {
            for _ in 0..find_ranges(&text, query).len() {
                hits.push(rect);
            }
        }
        hits
    }

    fn interactive_find_step(&mut self, forward: bool) -> bool {
        let (width, height) = self.viewport_size();
        let area = crate::ui::layout::Rect::from_size(0.0, 0.0, width, height);
        let hits = self.interactive_find_rects(area);
        if hits.is_empty() {
            self.interactive_find.current = None;
            self.dirty = true;
            return false;
        }
        let current = self.interactive_find.current;
        let next = match current {
            Some(c) if forward && c + 1 < hits.len() => c + 1,
            Some(c) if !forward && c > 0 => c - 1,
            Some(_) if forward => 0,
            Some(_) => hits.len() - 1,
            None if forward => 0,
            None => hits.len() - 1,
        };
        self.interactive_find.current = Some(next);
        let target = hits[next];
        if let Some(page) = self.interactive_page.as_ref() {
            let (_, body, _) = page.layout_entries(area);
            if target.top < body.top {
                page.scroll_by((body.top - target.top) / 90.0);
            } else if target.bottom > body.bottom {
                page.scroll_by(-(target.bottom - body.bottom) / 90.0);
            }
        }
        self.dirty = true;
        true
    }

    // ---- c006_drive（C-006 回归驱动）用的只读/小 helper；正常路径用 tabs 直接访问 ----
    pub fn drive_slide_index(&self) -> usize {
        self.active_tab().map(|tab| tab.slide_index).unwrap_or(0)
    }
    pub fn drive_slides_len(&self) -> usize {
        self.active_tab().map(|tab| tab.slides.len()).unwrap_or(0)
    }
    pub fn drive_slide_scroll(&self) -> f32 {
        self.active_tab().map(|tab| tab.slide_scroll).unwrap_or(0.0)
    }
    pub fn drive_set_slide_scroll(&mut self, value: f32) {
        if let Some(tab) = self.active_tab_mut() {
            tab.slide_scroll = value;
        }
    }
    pub fn drive_slide_doc(&self) -> Option<&crate::platform_macos::state::Document> {
        let tab = self.active_tab()?;
        tab.slide_docs.get(&tab.slide_index)
    }
    pub fn drive_document(&self) -> Option<&crate::platform_macos::state::Document> {
        self.active_tab().map(|tab| &tab.document)
    }

}

/// 递归收集工作区里的文档文件（跳过隐藏目录 / 构建目录）。
fn collect_documents(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 5 || out.len() >= 400 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if matches!(
                name.as_ref(),
                "node_modules" | "target" | "assets" | "dist" | "build"
            ) {
                continue;
            }
            collect_documents(&path, depth + 1, out);
        } else if file_type.is_file() {
            let ext = path
                .extension()
                .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if matches!(ext.as_str(), "md" | "markdown" | "mc" | "mcb" | "txt") {
                out.push(path);
            }
        }
    }
}

unsafe extern "C-unwind" fn release_frame_data(
    _info: *mut c_void,
    data: NonNull<c_void>,
    size: usize,
) {
    // 收回 `make_cg_image` 交给 CGDataProvider 的 Box<[u8]>。
    let slice = std::ptr::slice_from_raw_parts_mut(data.as_ptr() as *mut u8, size);
    drop(Box::from_raw(slice));
}

fn make_cg_image(bytes: Vec<u8>, width: u32, height: u32) -> Option<CFRetained<CGImage>> {
    if width == 0 || height == 0 || bytes.len() < width as usize * height as usize * 4 {
        return None;
    }
    let boxed: Box<[u8]> = bytes.into_boxed_slice();
    let len = boxed.len();
    let data = Box::into_raw(boxed) as *mut u8;
    let provider = unsafe {
        CGDataProvider::with_data(
            std::ptr::null_mut(),
            data as *const c_void,
            len,
            Some(release_frame_data),
        )
    }?;
    let space = CGColorSpace::new_device_rgb()?;
    let bitmap_info =
        CGBitmapInfo(CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0);
    unsafe {
        CGImage::new(
            width as usize,
            height as usize,
            8,
            32,
            width as usize * 4,
            Some(&space),
            bitmap_info,
            Some(&provider),
            std::ptr::null(),
            true,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}

/// 标脏：下一次 display link tick 里 `setNeedsDisplay:`。
pub fn mark_dirty() {
    with_runtime(|runtime| runtime.dirty = true);
}

/// 立刻请求一次重画（初始化/用户操作后；display link tick 也会兜底）。
pub fn request_redraw() {
    let view = with_runtime(|runtime| {
        runtime.dirty = true;
        runtime.view.clone()
    });
    if let Some(view) = view {
        view.as_super().setNeedsDisplay(true);
    }
}

/// 主队列 `dispatch_async`（后台线程 → 主线程的投递载体，见 `event.rs`）。
pub fn dispatch_main<F: FnOnce() + Send + 'static>(work: F) {
    use dispatch2::DispatchQueue;
    DispatchQueue::main().exec_async(work);
}

/// 后台线程 → 主队列投递入口（`event::post` 会调用）。
pub fn deliver_user_event(event: event::UserEvent) {
    event::deliver(event);
}

/// 主线程上开一个 display link：回调只标脏 + setNeedsDisplay，不直接碰 Skia。
pub fn start_display_link(delegate: &AppDelegate, view: &DocView) {
    use objc2::sel;
    let link = unsafe {
        view.as_super()
            .displayLinkWithTarget_selector(any_ref(delegate), sel!(displayLinkFired:))
    };
    unsafe {
        link.addToRunLoop_forMode(
            &objc2_foundation::NSRunLoop::mainRunLoop(),
            objc2_foundation::NSRunLoopCommonModes,
        );
    }
    with_runtime(|runtime| runtime.display_link = Some(link));
}

pub fn stop_display_link() {
    with_runtime(|runtime| {
        if let Some(link) = runtime.display_link.take() {
            link.invalidate();
        }
    });
}

/// 文稿的旧 `Document` 嵌入块动作（`embed_action_at` 用；c006_drive 的演示路径也共享类型）。
fn doc_embed_action(
    doc: &crate::platform_macos::state::Document,
    area: crate::ui::layout::Rect,
    scroll: f32,
    x: f32,
    y: f32,
) -> Option<crate::platform_macos::state::EmbedAction> {
    doc.embed_action(area, scroll, x, y)
}


/// 在 `text` 里找 `needle` 的全部出现（大小写不敏感），返回原文字节范围。
fn find_ranges(text: &str, needle: &str) -> Vec<(usize, usize)> {
    let needle = needle.to_lowercase();
    if text.is_empty() || needle.is_empty() {
        return Vec::new();
    }
    let mut lowered = String::with_capacity(text.len());
    let mut map: Vec<usize> = Vec::with_capacity(text.len() + 1);
    for (bi, ch) in text.char_indices() {
        for lower in ch.to_lowercase() {
            lowered.push(lower);
            for _ in 0..lower.len_utf8() {
                map.push(bi);
            }
        }
    }
    map.push(text.len());
    let mut out = Vec::new();
    let mut from = 0usize;
    while from < lowered.len() {
        let Some(relative) = lowered[from..].find(&needle) else {
            break;
        };
        let start = from + relative;
        let end = start + needle.len();
        out.push((map[start], map[end]));
        from = end.max(start + 1);
    }
    out
}

/// 文稿查找条（`FindState`）：一条 34pt 的查询条画在编辑器区域顶部。
/// C-009 #37：旧文档布局里的代码行屏幕矩形（对应文稿编辑的 `DocPane::code_line_rects`）。
fn presentation_code_lines(
    doc: &crate::platform_macos::state::Document,
    area: crate::ui::layout::Rect,
    scroll: f32,
) -> Vec<(usize, usize, crate::ui::layout::Rect, crate::ui::layout::Rect)> {
    let mut out = Vec::new();
    for (block_idx, ranged) in doc.parsed.blocks.iter().enumerate() {
        if !matches!(ranged.block, crate::ui::document::Block::Code { .. }) {
            continue;
        }
        let Some(body) = crate::ui::document::code_body_rect(&doc.layout, block_idx, area, scroll)
        else {
            continue;
        };
        let mut line_idx = 0usize;
        for line in doc.layout.lines.iter().filter(|line| line.block == block_idx) {
            if !matches!(
                line.decoration,
                crate::ui::document::Decoration::CodeBackground { .. }
            ) {
                continue;
            }
            let top = area.top + line.y - scroll;
            let rect = crate::ui::layout::Rect::new(
                body.left,
                top,
                body.right,
                top + line.height,
            );
            out.push((block_idx, line_idx, body, rect));
            line_idx += 1;
        }
    }
    out
}

fn paint_manuscript_find_bar(
    list: &mut DrawList,
    area: crate::ui::layout::Rect,
    find: &crate::platform_macos::text_input::FindState,
) {
    let bar_h = 34.0_f32.min(area.height());
    let bar = crate::ui::layout::Rect::new(area.left, area.top, area.right, area.top + bar_h);
    list.push_clip(bar);
    list.rect(bar, 0xF1F3F5);
    list.line_seg(
        (area.left, bar.bottom - 0.5),
        (area.right, bar.bottom - 0.5),
        0xCBD5E1,
        1.0,
    );
    let style = crate::ui::draw::TextStyle::Search;
    let label = if find.query.is_empty() && find.marked.is_empty() {
        "Type to find in this document".to_owned()
    } else {
        let count = if find.query.is_empty() {
            0
        } else {
            find_ranges_text(&find.query).len()
        };
        let base = format!("Find: {}{}", find.query, find.marked);
        if count == 0 {
            base
        } else {
            format!("{base}    {} match{}", count, if count == 1 { "" } else { "es" })
        }
    };
    list.text(
        crate::ui::layout::Rect::new(
            area.left + 14.0,
            area.top + 7.0,
            (area.right - 14.0).max(area.left + 20.0),
            area.top + 27.0,
        ),
        label,
        style,
        0x111827,
    );
    list.pop_clip();
}

/// C-009 #37：独立互动页查找条（与文稿查找条同款视觉；显示总命中 / 当前）。
fn paint_interactive_find_bar(
    list: &mut DrawList,
    area: crate::ui::layout::Rect,
    find: &crate::platform_macos::text_input::FindState,
    count: usize,
) {
    let bar_h = 34.0_f32.min(area.height());
    let bar = crate::ui::layout::Rect::new(area.left, area.top, area.right, area.top + bar_h);
    list.push_clip(bar);
    list.rect(bar, 0xF1F3F5);
    list.line_seg(
        (area.left, bar.bottom - 0.5),
        (area.right, bar.bottom - 0.5),
        0xCBD5E1,
        1.0,
    );
    let label = if find.query.is_empty() && find.marked.is_empty() {
        "Type to find in this page".to_owned()
    } else {
        let mut text = format!("Find: {}{}", find.query, find.marked);
        text.push_str(&format!(
            "    {} match{}{}",
            count,
            if count == 1 { "" } else { "es" },
            match (find.current, count) {
                (Some(current), _) if count > 0 => format!(" · {}/{}", current + 1, count),
                _ => String::new(),
            }
        ));
        text
    };
    list.text(
        crate::ui::layout::Rect::new(
            area.left + 14.0,
            area.top + 7.0,
            (area.right - 14.0).max(area.left + 20.0),
            area.top + 27.0,
        ),
        label,
        crate::ui::draw::TextStyle::Search,
        0x111827,
    );
    list.pop_clip();
}

fn find_ranges_text(query: &str) -> Vec<(usize, usize)> {
    // 只有计数需要：用 query 自身的字符数近似（调用方一般只做显示）。
    if query.is_empty() {
        Vec::new()
    } else {
        vec![(0, query.len())]
    }
}
