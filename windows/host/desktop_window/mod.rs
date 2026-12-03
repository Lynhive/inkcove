//! 不抢焦点的桌面卡片；桌面模式锚定在壁纸图标层之上、普通窗口之下，置顶与贴边抽屉模式独立浮动。
mod capsule;
mod window_appearance;
use window_appearance::*;
mod window_geometry;
mod window_proc;
use window_geometry::*;
use window_proc::wndproc;
mod chat;
mod composer;
mod context;
pub mod data_widget;
pub(crate) mod dock;
pub mod embedded;
pub mod folder;
#[cfg(test)]
mod folder_tests;
#[cfg(test)]
mod interaction_tests;
mod live;
mod navigation;
mod painting;
mod shell_layer;
pub(crate) mod shortcut_icon;
mod shortcuts;
mod snap_overlay;
#[cfg(test)]
mod tests;
mod tree;
mod utility_views;
mod wake;
pub mod widgets;

use crate::{
    gfx::Renderer,
    platform,
    ui::{draw::DrawList, layout::Rect},
};
use std::{
    collections::BTreeMap,
    sync::mpsc::{self, Receiver, Sender},
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
};

pub const MESSAGE: u32 = WM_APP + 80;
pub const READY: u32 = WM_APP + 81;
pub const TIMER: usize = 0x4d44_534b;
const LIVE_TIMER: usize = 0x4d44_4c56;

#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub appearance: mochi_core::desktop_cards::Appearance,
    pub id: String,
    pub title: String,
    /// 屏幕像素；下面的尺寸是 DIP。
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub locked: bool,
    pub dark: bool,
    /// 嵌在墨池主窗口（右侧栏）里绘制：不画置顶与胶囊按钮，使用主题底色。
    pub embedded: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub checked: Option<bool>,
    pub meta: mochi_core::desktop_cards::RowMeta,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputMode {
    #[default]
    None,
    AiChat,
    Search,
    AddTask,
    QuickNote,
}

pub(super) fn effective_input_mode(spec: &Spec, view: &View, active: InputMode) -> InputMode {
    if spec.appearance.capsule || spec.embedded {
        return InputMode::None;
    }
    if widgets::has_chat(view) {
        return InputMode::AiChat;
    }
    match active {
        InputMode::Search if utility_views::has_search_bar(spec, view) => InputMode::Search,
        InputMode::AddTask if utility_views::has_schedule_add_bar(spec, view) => InputMode::AddTask,
        InputMode::QuickNote if utility_views::has_quick_note_bar(spec, view) => {
            InputMode::QuickNote
        }
        _ => InputMode::None,
    }
}

pub(super) fn module_icon_glyph(m: mochi_core::desktop_cards::Module) -> crate::ui::icons::Icon {
    use crate::ui::icons::Icon;
    use mochi_core::desktop_cards::Module;
    match m {
        Module::Home | Module::QuickNav => Icon::HOME,
        Module::Schedule => Icon::CALENDAR,
        Module::Inbox => Icon::INBOX,
        Module::QuickNote => Icon::PENCIL_LINE,
        Module::Recent | Module::Pomodoro | Module::Clock => Icon::CLOCK,
        Module::Favorites => Icon::STAR,
        Module::Knowledge | Module::Exam => Icon::BOOK_OPEN,
        Module::Document | Module::Base | Module::Canvas => Icon::FILE_TEXT,
        Module::Folder => Icon::FOLDER_OPEN,
        Module::Search => Icon::SEARCH,
        Module::Ai | Module::AgentConfig => Icon::BOT,
        Module::Templates => Icon::FILE_PLUS,
        Module::Automations => Icon::GIT_BRANCH,
        Module::Custom => Icon::SLIDERS_HORIZONTAL,
        Module::Shortcuts => Icon::LAYOUT_GRID,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub folder_selected: std::collections::BTreeSet<String>,
    pub workspace: std::path::PathBuf,
    pub tree_rows: Vec<crate::shell::Row>,
    pub tree_loading: Vec<std::path::PathBuf>,
    pub item_styles: BTreeMap<String, mochi_core::desktop_cards::ItemStyle>,
    pub tab_scroll: Option<usize>,
    pub shortcut_insertion: Option<usize>,
    pub studio: mochi_core::desktop_cards::studio::Studio,
    pub live: widgets::Live,
    pub widget_rows: BTreeMap<String, Vec<Row>>,
    pub widget_offsets: BTreeMap<String, usize>,
    pub chat_offsets: BTreeMap<usize, crate::ui::ai_markdown::Offsets>,
    pub module: Option<mochi_core::desktop_cards::Module>,
    pub interaction: mochi_core::desktop_cards::Interaction,
    pub presentation: mochi_core::desktop_cards::Presentation,
    pub search_query: String,
    pub active_input: InputMode,
    pub collapsed: std::collections::BTreeSet<String>,
    pub month_offset: i32,
    pub page_id: String,
    pub tabs: Vec<(String, String)>,
    pub subtitle: String,
    pub rows: Vec<Row>,
    pub empty: String,
    pub error: bool,
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EventKind {
    Capsule,
    Folder {
        page: String,
        command: folder::Command,
        paths: Vec<String>,
    },
    Refresh,
    ManagePage(String),
    ShortcutDelete(String),
    ShortcutMove(String, usize),
    ItemStyle {
        page: String,
        item: String,
        style: mochi_core::desktop_cards::ItemStyle,
    },
    TreeOpen(String),
    Timer(bool),
    AiSend(String),
    AiStop,
    AiSession(Option<String>),
    Drop(Vec<String>),
    Widget(String, mochi_core::desktop_cards::studio::Trigger),
    WidgetRow(String, String),
    WidgetRowToggle(String, String),
    SearchQuery {
        page: String,
        query: String,
    },
    CreateTask {
        title: String,
    },
    CreateQuickNote {
        content: String,
    },
    Manage,
    Hide,
    Lock,
    Pin,
    Undock,
    CalendarExpanded,
    Page(String),
    Open,
    Row {
        page: String,
        row: String,
        toggle: bool,
    },
    Geometry {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
}

#[derive(Debug, Clone)]
pub struct Event {
    pub card: String,
    pub kind: EventKind,
}

#[derive(Clone, Debug, PartialEq)]
enum Hit {
    Capsule,
    FolderCommand(folder::Command),
    FolderGroup(String),
    TabScroll(i32),
    TreeToggle(String),
    TreeOpen(String),
    AiComposer,
    AiScroll(usize, crate::ui::ai_markdown::ScrollId, u32),
    AiLink(String),
    AiCopy(String),
    Timer(bool),
    AiHistory,
    AiSend,
    Widget(String, mochi_core::desktop_cards::studio::Trigger),
    WidgetRow(String, String),
    WidgetRowToggle(String, String),
    WidgetScroll(String, i32),
    InlineInput(InputMode),
    SearchClear,
    Manage,
    Hide,
    Lock,
    Pin,
    Undock,
    CalendarExpanded,
    Month(i32),
    Folder(String),
    Page(String),
    Open,
    Row(String, bool),
    Previous,
    Next,
}

struct State {
    folder_drag: Option<(f32, f32)>,
    folder_anchor: Option<String>,
    tree: tree::Tree,
    shortcut_drag: Option<shortcuts::Drag>,
    spec: Spec,
    view: View,
    owner: HWND,
    tx: Sender<Event>,
    renderer: Renderer,
    list: DrawList,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    focused: Option<Hit>,
    offset: usize,
    allow_z: bool,
    dragging: bool,
    context_active: bool,
    owned: bool,
    window_hover: bool,
    dock: dock::DockState,
    composer: Option<HWND>,
    input_brush: HBRUSH,
    input_font: HFONT,
    input_font_size: i32,
    input_font_family: String,
    live_timer_period: u32,
    live_runtime: live::Runtime,
    composer_drag: bool,
    input_anchor: usize,
    active_input: InputMode,
    /// DWM 会对卡片后面的壁纸做模糊；绘制目标是透明的。
    glass: bool,
    passthrough: bool,
    hidden_for_fullscreen: bool,
    spotlight_until: Option<std::time::Instant>,
    invalidations: u64,
}

pub struct Manager {
    windows: BTreeMap<String, HWND>,
    // Explorer 销毁宿主时也会销毁子窗口；保留最后一份数据供备用检查重建。
    cards: BTreeMap<String, (Spec, View)>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    layer: shell_layer::Layer,
    spotlight: Option<std::time::Instant>,
}

impl Default for Manager {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            windows: BTreeMap::new(),
            cards: BTreeMap::new(),
            tx,
            rx,
            layer: Default::default(),
            spotlight: None,
        }
    }
}

impl Manager {
    pub fn refresh_theme(&self, dark: bool) {
        for &hwnd in self.windows.values() {
            // SAFETY: `Manager` 仅在 UI 线程运行，独占借用各卡片窗口的 `State`。
            unsafe {
                if let Some(s) = state(hwnd) {
                    s.spec.dark = dark;
                    let _ = s.renderer.refresh_text_formats();
                    s.input_font_size = 0;
                    apply_frame(hwnd, &s.spec);
                }
            }
            invalidate(hwnd);
        }
    }

    pub fn refresh_fonts(&self) {
        for &hwnd in self.windows.values() {
            // SAFETY: `Manager` 仅在 UI 线程运行，独占借用各卡片窗口的 `State`。
            unsafe {
                if let Some(s) = state(hwnd) {
                    let _ = s.renderer.refresh_text_formats();
                    s.input_font_size = 0;
                    s.input_font_family.clear();
                }
            }
            invalidate(hwnd);
        }
    }

    pub fn refresh_language(&self) {
        let title =
            windows::core::HSTRING::from(mochi_i18n::text("app.desktop_cards.window_title"));
        for &hwnd in self.windows.values() {
            // SAFETY: `hwnd` 为管理器持有的卡片句柄，`title` 以 NUL 结尾。
            unsafe {
                let _ = SetWindowTextW(hwnd, &title);
            }
            invalidate(hwnd);
        }
    }

    pub fn clear_composer(&self, id: &str) {
        if let Some(&hwnd) = self.windows.get(id) {
            // SAFETY: UI 线程读取卡片子 `EDIT` 控件并清空其文本。
            unsafe {
                if let Some(edit) = state(hwnd).and_then(|s| s.composer) {
                    let _ = SetWindowTextW(edit, w!(""));
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn sync(&mut self, owner: HWND, cards: Vec<(Spec, View)>) -> Vec<String> {
        let obsolete: Vec<_> = self
            .windows
            .keys()
            .filter(|id| !cards.iter().any(|(s, _)| &s.id == *id))
            .cloned()
            .collect();
        for id in obsolete {
            self.cards.remove(&id);
            if let Some(hwnd) = self.windows.remove(&id) {
                // SAFETY: 已从 `self.windows` 移除所有权，在 UI 线程销毁对应卡片窗口。
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
        let mut errors = Vec::new();
        for (spec, mut view) in cards {
            widgets::prepare_live(&spec, &mut view);
            let mut draft = None;
            self.cards
                .insert(spec.id.clone(), (spec.clone(), view.clone()));
            if let Some(&hwnd) = self.windows.get(&spec.id) {
                if !is_card_window(hwnd) {
                    self.windows.remove(&spec.id);
                }
            }
            if let Some(&hwnd) = self.windows.get(&spec.id) {
                // SAFETY: `hwnd` 已通过 `is_card_window` 校验，在 UI 线程无重入地对账并更新 `State`。
                let flags = unsafe {
                    if let Some(s) = state(hwnd) {
                        let opacity_changed = s.spec.appearance.opacity != spec.appearance.opacity
                            || s.spec.appearance.background_color
                                != spec.appearance.background_color
                            || s.spec.dark != spec.dark;
                        let frame_changed = opacity_changed
                            || s.spec.appearance.show_border != spec.appearance.show_border
                            || s.spec.appearance.corner_radius != spec.appearance.corner_radius
                            || s.spec.appearance.font_color != spec.appearance.font_color;
                        let mode_changed = s.spec.appearance.edge_dock != spec.appearance.edge_dock
                            || s.spec.appearance.pinned != spec.appearance.pinned
                            || s.spec.appearance.dock_speed != spec.appearance.dock_speed
                            || s.spec.locked != spec.locked;
                        let reveal_dock = spec.appearance.edge_dock
                            && (!s.spec.appearance.edge_dock
                                || s.spec.x != spec.x
                                || s.spec.y != spec.y);
                        let resize = s.spec.appearance.edge_dock != spec.appearance.edge_dock
                            || s.spec.appearance.capsule != spec.appearance.capsule
                            || s.spec.width != spec.width
                            || s.spec.height != spec.height
                            || s.spec.x != spec.x
                            || s.spec.y != spec.y;
                        if reveal_dock && !s.dragging && !s.context_active {
                            s.dock.reveal_for(std::time::Duration::from_millis(2600));
                        }
                        let spec_changed = s.spec != spec;
                        if s.view.page_id != view.page_id {
                            s.offset = 0;
                            s.focused = None;
                            s.folder_anchor = None;
                            if s.active_input != InputMode::None {
                                s.active_input = InputMode::None;
                                if let Some(edit) = s.composer {
                                    let _ = SetWindowTextW(edit, w!(""));
                                }
                            }
                        } else if spec.appearance.capsule && s.active_input != InputMode::None {
                            s.active_input = InputMode::None;
                        }
                        let mut view = view;
                        s.active_input = match effective_input_mode(&spec, &view, s.active_input) {
                            InputMode::AiChat => InputMode::None,
                            other => other,
                        };
                        view.active_input = effective_input_mode(&spec, &view, s.active_input);
                        if view.active_input == InputMode::Search {
                            if let Some(edit) = s.composer {
                                view.search_query =
                                    composer::value(edit).replace(['\r', '\n'], " ");
                            }
                        }
                        view.tab_scroll = if s.view.page_id == view.page_id {
                            s.view.tab_scroll
                        } else {
                            None
                        };
                        if s.shortcut_drag.is_some() {
                            view.shortcut_insertion = s.view.shortcut_insertion;
                        }
                        if s.view.live.now != 0
                            && view.live.now != 0
                            && live::same_clock_content(
                                &spec,
                                &view,
                                s.view.live.now,
                                view.live.now,
                            )
                        {
                            view.live.now = s.view.live.now;
                        }
                        let follow_chat = widgets::has_chat(&view)
                            && (s.view.live.messages.is_empty()
                                || s.offset + 30
                                    >= painting::scroll_max(&s.spec, &s.view, area(hwnd)));
                        if s.view.page_id == view.page_id {
                            s.folder_anchor = s
                                .folder_anchor
                                .take()
                                .filter(|anchor| view.rows.iter().any(|row| &row.id == anchor));
                            view.folder_selected = s
                                .view
                                .folder_selected
                                .iter()
                                .filter(|id| view.rows.iter().any(|r| &r.id == *id))
                                .cloned()
                                .collect();
                            view.widget_offsets = s.view.widget_offsets.clone();
                            if s.view.live.title == view.live.title {
                                view.chat_offsets = s.view.chat_offsets.clone();
                            }
                            view.collapsed = s.view.collapsed.clone();
                            view.month_offset = s.view.month_offset;
                            for row in &view.rows {
                                if row.meta.directory
                                    && !s.view.rows.iter().any(|old| old.meta.path == row.meta.path)
                                {
                                    view.collapsed.insert(row.meta.path.clone());
                                }
                            }
                        } else {
                            s.folder_anchor = None;
                            view.collapsed = view
                                .rows
                                .iter()
                                .filter(|r| r.meta.directory)
                                .map(|r| r.meta.path.clone())
                                .collect();
                        }
                        s.spec = spec.clone();
                        let old_view = std::mem::replace(&mut s.view, view);
                        tree::sync(s);
                        let prev_offset = s.offset;
                        if follow_chat {
                            s.offset = painting::scroll_max(&s.spec, &s.view, area(hwnd));
                        }
                        let view_changed = s.view != old_view || s.offset != prev_offset;
                        (
                            resize && !s.dragging && !s.context_active,
                            opacity_changed,
                            frame_changed,
                            mode_changed && !s.context_active,
                            spec_changed || view_changed,
                        )
                    } else {
                        (false, false, false, false, false)
                    }
                };
                if flags.0 {
                    place(hwnd, &spec);
                }
                if flags.1 {
                    apply_opacity(hwnd, &spec);
                } else if flags.2 {
                    apply_frame(hwnd, &spec);
                }
                if flags.3 {
                    dock::configure(hwnd);
                }
                if flags.4 {
                    // SAFETY: `flags` 借用已结束，此时在 UI 线程同步输入控件不会产生 `State` 双重借用。
                    unsafe {
                        widgets::sync_input(hwnd);
                    }
                    invalidate(hwnd);
                }
            } else {
                if let Some(prev) = self.windows.get(&spec.id).copied() {
                    draft = composer_draft(prev);
                }
                match create(owner, spec.clone(), view, self.tx.clone()) {
                    Ok(hwnd) => {
                        restore_composer_draft(hwnd, draft.as_deref());
                        self.windows.insert(spec.id, hwnd);
                    }
                    Err(e) => errors.push(format!("{}：{e}", spec.title)),
                }
            }
        }
        self.arrange(owner);
        errors
    }

    pub fn arrange(&mut self, owner: HWND) {
        self.repair_bindings(owner);
        if self
            .spotlight
            .is_some_and(|until| std::time::Instant::now() < until)
        {
            return;
        }
        self.spotlight = None;
        let dnd = dock::fullscreen_do_not_disturb();
        for &hwnd in self.windows.values() {
            // SAFETY: 经 `is_card_window` 验证后在 UI 线程更新全屏免打扰显隐状态。
            unsafe {
                if !is_card_window(hwnd) {
                    continue;
                }
                let Some(s) = state(hwnd) else { continue };
                if s.spec.appearance.pinned && !s.spec.appearance.edge_dock {
                    if dnd && !s.hidden_for_fullscreen {
                        s.hidden_for_fullscreen = true;
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    } else if !dnd && s.hidden_for_fullscreen {
                        s.hidden_for_fullscreen = false;
                        #[cfg(not(test))]
                        {
                            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        }
                    }
                }
            }
        }
        let handles: Vec<_> = self
            .windows
            .values()
            .copied()
            // SAFETY: 只读筛选有效桌面卡片窗口句柄，借用在闭包内立即结束。
            .filter(|hwnd| unsafe {
                is_card_window(*hwnd) && state(*hwnd).is_some_and(|s| desktop_bound(&s.spec))
            })
            .collect();
        self.layer.arrange(owner, &handles);
    }

    fn repair_bindings(&mut self, owner: HWND) {
        let repairs: Vec<_> = self
            .cards
            .iter()
            .filter_map(|(id, cached)| {
                let hwnd = self.windows.get(id).copied()?;
                (!is_card_window(hwnd)).then(|| (id.clone(), cached.0.clone(), cached.1.clone()))
            })
            .collect();
        for (id, spec, view) in repairs {
            if let Ok(replacement) = create(owner, spec.clone(), view.clone(), self.tx.clone()) {
                self.windows.insert(id.clone(), replacement);
                self.cards.insert(id, (spec, view));
            }
        }
    }

    pub fn events(&mut self) -> Vec<Event> {
        self.rx.try_iter().take(64).collect()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.windows.contains_key(id)
    }

    pub fn locate(&mut self, id: &str) {
        self.locate_with_draft(id, None);
    }

    pub fn locate_with_draft(&mut self, id: &str, draft: Option<(i32, i32, u32, u32, bool, bool)>) {
        if let Some(&hwnd) = self.windows.get(id) {
            // 用户显式定位：若为贴边抽屉则主动滑出保持 4.5 秒，并绘制高亮聚光框。
            // SAFETY: 分阶段短暂借用 `state(hwnd)` 并克隆 `spec` 后再调用可能触发同步消息的窗口 API，避免重入别名。
            unsafe {
                let mut updated_spec = None;
                if let Some(s) = state(hwnd) {
                    if let Some((x, y, width, height, edge_dock, pinned)) = draft {
                        s.spec.x = x;
                        s.spec.y = y;
                        s.spec.width = width;
                        s.spec.height = height;
                        s.spec.appearance.edge_dock = edge_dock;
                        s.spec.appearance.pinned = pinned;
                    }
                    if s.spec.appearance.edge_dock {
                        s.dock.reveal_for(std::time::Duration::from_millis(4500));
                    }
                    s.spotlight_until =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(3));
                    updated_spec = Some(s.spec.clone());
                }
                if let Some(spec) = &updated_spec {
                    place(hwnd, spec);
                    apply_frame(hwnd, spec);
                    dock::configure(hwnd);
                }
                live::sync(hwnd);
                let floating = updated_spec
                    .as_ref()
                    .is_some_and(|spec| spec.appearance.edge_dock || spec.appearance.pinned);
                if let Some(s) = state(hwnd) {
                    s.allow_z = true;
                }
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    hwnd,
                    Some(if floating { HWND_TOPMOST } else { HWND_TOP }),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = SetForegroundWindow(hwnd);
                if let Some(s) = state(hwnd) {
                    s.allow_z = false;
                }
                let info = FLASHWINFO {
                    cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                    hwnd,
                    dwFlags: FLASHW_CAPTION,
                    uCount: 3,
                    dwTimeout: 180,
                };
                let _ = FlashWindowEx(&info);
                invalidate(hwnd);
            }
            self.spotlight = Some(std::time::Instant::now() + std::time::Duration::from_secs(3));
        }
    }

    pub fn repair_positions(&self) {
        for &hwnd in self.windows.values() {
            // SAFETY: UI 线程短暂借用 `State` 克隆 `Spec`，随后在借用外调用 `place`。
            let spec = unsafe { state(hwnd).map(|s| s.spec.clone()) };
            if let Some(spec) = spec {
                place(hwnd, &spec);
            }
        }
    }
}

/// # Safety
/// 仅供 `EnumDisplayMonitors` 同步回调使用，`lp` 必须指向栈上有效的 `Vec<(i32, i32, i32, i32)>`。
unsafe extern "system" fn collect_monitor_topology(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    lp: LPARAM,
) -> windows::core::BOOL {
    // SAFETY: `EnumDisplayMonitors` 在当前线程串行回调，`lp` 指向 `display_topology_key` 的局部变量 `monitors`。
    unsafe {
        let out = &mut *(lp.0 as *mut Vec<(i32, i32, i32, i32)>);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let r = info.rcMonitor;
            out.push((r.left, r.top, r.right - r.left, r.bottom - r.top));
        }
    }
    true.into()
}

pub(crate) fn format_topology_key(monitors: &mut [(i32, i32, i32, i32)]) -> String {
    if monitors.is_empty() {
        return String::new();
    }
    monitors.sort_unstable();
    let parts: Vec<String> = monitors
        .iter()
        .map(|(x, y, w, h)| format!("{x},{y},{w}x{h}"))
        .collect();
    format!("{}:{}", parts.len(), parts.join("|"))
}

/// 当前显示器拓扑指纹（屏幕数量 + 排序后的物理位置与分辨率），用于多屏插拔时分拓扑记忆卡片坐标。
pub fn display_topology_key() -> String {
    let mut monitors: Vec<(i32, i32, i32, i32)> = Vec::new();
    // SAFETY: `monitors` 在同步枚举返回前保持在栈上独占存活。
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor_topology),
            LPARAM(&mut monitors as *mut Vec<(i32, i32, i32, i32)> as isize),
        );
    }
    format_topology_key(&mut monitors)
}

impl Drop for Manager {
    fn drop(&mut self) {
        snap_overlay::destroy();
        self.layer.stop();
        for &hwnd in self.windows.values() {
            // SAFETY: 管理器析构时统一销毁所托管的卡片窗口。
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

/// # Safety
/// 调用方必须运行在 UI 线程上，且不得在同一调用栈内产生指向同一窗口 `State` 的重叠借用。
unsafe fn state(hwnd: HWND) -> Option<&'static mut State> {
    // SAFETY: `GWLP_USERDATA` 仅在 `WM_NCCREATE` 写入 `Box<State>` 指针并在 `WM_NCDESTROY` 清零；空指针由 `as_mut` 过滤。
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut() }
}

fn is_card_window(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    // SAFETY: `class` 为固定 64 单元栈缓冲；若 `hwnd` 已失效则安全返回 0。
    let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    class[..n] == "MochiDesktopCard".encode_utf16().collect::<Vec<_>>()
}

fn composer_draft(hwnd: HWND) -> Option<String> {
    // SAFETY: 在 UI 线程读取子 `EDIT` 控件当前草稿，`buffer` 容量按长度加 1 分配。
    unsafe {
        let edit = state(hwnd)?.composer?;
        let mut buffer = vec![0u16; GetWindowTextLengthW(edit).max(0) as usize + 1];
        let length = GetWindowTextW(edit, &mut buffer) as usize;
        Some(String::from_utf16_lossy(&buffer[..length]))
    }
}

fn restore_composer_draft(hwnd: HWND, draft: Option<&str>) {
    // SAFETY: 取出子 `EDIT` 句柄后借用即结束，再向其写入 NUL 结尾的 `HSTRING`。
    unsafe {
        if let (Some(edit), Some(draft)) = (state(hwnd).and_then(|s| s.composer), draft) {
            let _ = SetWindowTextW(edit, &windows::core::HSTRING::from(draft));
        }
    }
}

fn desktop_bound(spec: &Spec) -> bool {
    !spec.appearance.edge_dock && !spec.appearance.pinned
}

pub(crate) fn paint_preview_backdrop(list: &mut DrawList, dark: bool, rect: Rect) {
    let (top_color, bottom_color) = if dark {
        (0x1f2b3a, 0x352b42)
    } else {
        (0xc8d8e8, 0xe8dbc9)
    };
    let bands = 32;
    let h = rect.height().max(1.0);
    for i in 0..bands {
        let t = i as f32 / (bands - 1) as f32;
        let y0 = rect.top + h * i as f32 / bands as f32;
        let y1 = (rect.top + h * (i + 1) as f32 / bands as f32 + 1.0).min(rect.bottom);
        list.rect(
            Rect::new(rect.left, y0, rect.right, y1),
            crate::ui::theme::mix(bottom_color, top_color, t),
        );
    }
}

pub(crate) fn paint_preview(list: &mut DrawList, spec: &Spec, view: &View, rect: Rect) {
    painting::paint_card_preview(list, spec, view, rect);
}

fn create(owner: HWND, spec: Spec, mut view: View, tx: Sender<Event>) -> Result<HWND> {
    widgets::prepare_live(&spec, &mut view);
    // SAFETY: 获取当前进程模块句柄。
    let instance = unsafe { GetModuleHandleW(None)? };
    let wc = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(wndproc),
        hInstance: instance.into(),
        // SAFETY: 加载系统标准箭头光标。
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
        lpszClassName: w!("MochiDesktopCard"),
        ..Default::default()
    };
    // SAFETY: `wc` 指向有效的窗口过程与静态类名常量，重复注册失败可安全忽略。
    unsafe {
        let _ = RegisterClassW(&wc);
    }
    let s = Box::new(State {
        folder_drag: None,
        folder_anchor: None,
        tree: Default::default(),
        shortcut_drag: None,
        spec: spec.clone(),
        view: {
            let mut v = view;
            v.collapsed = v
                .rows
                .iter()
                .filter(|r| r.meta.directory)
                .map(|r| r.meta.path.clone())
                .collect();
            v
        },
        owner,
        tx,
        renderer: Renderer::new()?,
        list: DrawList::new(),
        hover: None,
        pressed: None,
        focused: None,
        offset: 0,
        allow_z: false,
        dragging: false,
        context_active: false,
        owned: false,
        window_hover: false,
        dock: {
            let mut d = dock::DockState::default();
            if spec.appearance.edge_dock {
                d.reveal_for(std::time::Duration::from_millis(2400));
            }
            d
        },
        composer: None,
        input_brush: HBRUSH::default(),
        input_font: HFONT::default(),
        input_font_size: 0,
        input_font_family: String::new(),
        live_timer_period: 0,
        live_runtime: Default::default(),
        composer_drag: false,
        input_anchor: 0,
        active_input: InputMode::None,
        glass: false,
        passthrough: false,
        hidden_for_fullscreen: false,
        spotlight_until: None,
        invalidations: 0,
    });
    let ptr = Box::into_raw(s);
    // 桌面卡片使用无 owner 的独立顶层工具窗口。
    // 主应用最小化时，卡片仍然显示。桌面模式由 `shell_layer` 将卡片定位在桌面图标层上方。
    // SAFETY: `ptr` 在 `WM_NCCREATE` 中写入 `GWLP_USERDATA`；若创建中途失败，`owned == false` 防止 `WM_NCDESTROY` 与下方错误分支双重释放。
    let result = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_LAYERED
                | if spec.appearance.edge_dock || spec.appearance.pinned {
                    WS_EX_TOPMOST
                } else {
                    WINDOW_EX_STYLE(0)
                },
            w!("MochiDesktopCard"),
            &windows::core::HSTRING::from(mochi_i18n::text("app.desktop_cards.window_title")),
            WS_POPUP | WS_THICKFRAME,
            spec.x,
            spec.y,
            spec.width as i32,
            spec.height as i32,
            None,
            None,
            Some(instance.into()),
            Some(ptr.cast()),
        )
    };
    let hwnd = match result {
        Ok(hwnd) => hwnd,
        Err(e) => {
            // SAFETY: `CreateWindowExW` 失败且 `owned` 仍为 `false`，此处唯一回收 `Box<State>`。
            unsafe {
                drop(Box::from_raw(ptr));
            }
            return Err(e);
        }
    };
    // SAFETY: 窗口创建已成功，标记 `owned = true` 将后续析构责任正式交给 `WM_NCDESTROY`。
    unsafe {
        if let Some(s) = state(hwnd) {
            s.owned = true;
            tree::attach(s, hwnd);
        }
    }
    place(hwnd, &spec);
    apply_opacity(hwnd, &spec);
    // SAFETY: `hwnd` 为刚创建的有效卡片窗口，启用拖放并同步子输入框。
    unsafe {
        windows::Win32::UI::Shell::DragAcceptFiles(hwnd, true);
        widgets::sync_input(hwnd);
    }
    // SAFETY: 上层无其他 `State` 借用，在 UI 线程初始化文件树状态。
    unsafe {
        if let Some(s) = state(hwnd) {
            tree::sync(s);
        }
    }
    dock::configure(hwnd);
    #[cfg(not(test))]
    // SAFETY: 以不抢焦点方式显示新创建的卡片窗口。
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Ok(hwnd)
}

fn invalidate(hwnd: HWND) {
    // SAFETY: 在 UI 线程递增失效计数并调用异步 `InvalidateRect`。
    unsafe {
        if let Some(s) = state(hwnd) {
            s.invalidations = s.invalidations.saturating_add(1);
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn area(hwnd: HWND) -> Rect {
    let (w, h) = platform::client_size_dips(hwnd);
    Rect::new(0.0, 0.0, w, h)
}

/// 钳制到最近的工作区，已断开和负坐标的显示器也不例外。
fn cursor_inside_window(hwnd: HWND) -> bool {
    // SAFETY: `pt` 与 `r` 为栈上有效结构；句柄无效时 `GetWindowRect` 返回 `Err`。
    unsafe {
        let mut pt = POINT::default();
        let mut r = RECT::default();
        GetCursorPos(&mut pt).is_ok()
            && GetWindowRect(hwnd, &mut r).is_ok()
            && pt.x >= r.left
            && pt.x < r.right
            && pt.y >= r.top
            && pt.y < r.bottom
    }
}

fn emit(hwnd: HWND, kind: EventKind) {
    // SAFETY: 短暂借用 `State` 克隆通道发送端与宿主句柄，立即释放借用。
    let event = unsafe {
        state(hwnd).map(|s| {
            (
                s.tx.clone(),
                s.owner,
                Event {
                    card: s.spec.id.clone(),
                    kind,
                },
            )
        })
    };
    if let Some((tx, owner, event)) = event {
        if tx.send(event).is_ok() {
            // SAFETY: 异步唤醒宿主窗口消费通道，不阻塞或重入当前卡片窗口状态。
            unsafe {
                let _ = PostMessageW(Some(owner), MESSAGE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn emit_geometry(hwnd: HWND) {
    // SAFETY: 在 UI 线程对账卡片屏幕矩形与抽屉展开坐标，并在 `emit` 前结束 `state(hwnd)` 借用。
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let width = ((r.right - r.left) as f32 / scale).round() as u32;
        let height = if state(hwnd).is_some_and(|s| s.spec.appearance.capsule) {
            state(hwnd).unwrap().spec.height
        } else {
            ((r.bottom - r.top) as f32 / scale).round() as u32
        };
        let mut x = r.left;
        let mut y = r.top;
        if let Some(s) = state(hwnd) {
            if s.spec.appearance.edge_dock && !s.dock.suspended {
                let anchor_pt = if s.dock.progress < 0.99 {
                    POINT {
                        x: s.spec.x,
                        y: s.spec.y,
                    }
                } else {
                    POINT {
                        x: (r.left + r.right) / 2,
                        y: (r.top + r.bottom) / 2,
                    }
                };
                let monitor = MonitorFromPoint(anchor_pt, MONITOR_DEFAULTTONEAREST);
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    let mut probe = s.spec.clone();
                    probe.width = width;
                    probe.height = height;
                    if s.dock.progress >= 0.99 {
                        probe.x = r.left;
                        probe.y = r.top;
                        s.dock.reveal_for(std::time::Duration::from_millis(1500));
                    }
                    let (open_x, open_y, _) = dock::edge_position(&probe, info.rcWork, scale, 1.0);
                    x = open_x;
                    y = open_y;
                    if s.dock.progress >= 0.99 && (r.left != x || r.top != y) {
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            x,
                            y,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                } else if s.dock.progress < 0.99 {
                    x = s.spec.x;
                    y = s.spec.y;
                }
                if s.dock.progress < 0.99
                    && (x, y, width, height) == (s.spec.x, s.spec.y, s.spec.width, s.spec.height)
                {
                    return;
                }
            }
            s.spec.x = x;
            s.spec.y = y;
            s.spec.width = width;
            s.spec.height = height;
        }
        emit(
            hwnd,
            EventKind::Geometry {
                x,
                y,
                width,
                height,
            },
        );
    }
}

pub(super) fn activate_inline_input(hwnd: HWND, mode: InputMode) {
    // SAFETY: 先更新 `State` 并结束借用，再调用 `widgets::sync_input` 与子 `EDIT` 聚焦，杜绝同步消息重入别名。
    unsafe {
        let mut seed_text: Option<String> = None;
        if let Some(s) = state(hwnd) {
            let prev = s.active_input;
            s.active_input = mode;
            s.view.active_input = effective_input_mode(&s.spec, &s.view, mode);
            if prev != mode {
                seed_text = Some(if mode == InputMode::Search {
                    s.view.search_query.clone()
                } else {
                    String::new()
                });
            }
        }
        widgets::sync_input(hwnd);
        if let Some(edit) = state(hwnd).and_then(|s| s.composer) {
            if let Some(text) = seed_text {
                let _ = SetWindowTextW(edit, &windows::core::HSTRING::from(text.as_str()));
                let end = text.encode_utf16().count();
                SendMessageW(edit, 0x00b1, Some(WPARAM(end)), Some(LPARAM(end as isize)));
            }
            let _ = SetForegroundWindow(hwnd);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(edit));
            let _ = HideCaret(Some(edit));
        }
    }
    invalidate(hwnd);
}

pub(super) fn exit_inline_input(hwnd: HWND, clear_text: bool) {
    // SAFETY: 在释放 `state(hwnd)` 借用后再调用 `widgets::sync_input`。
    unsafe {
        if let Some(s) = state(hwnd) {
            if s.active_input == InputMode::None {
                return;
            }
            s.active_input = InputMode::None;
            s.view.active_input = effective_input_mode(&s.spec, &s.view, InputMode::None);
            if clear_text {
                if let Some(edit) = s.composer {
                    let _ = SetWindowTextW(edit, w!(""));
                }
            }
        }
        widgets::sync_input(hwnd);
    }
    invalidate(hwnd);
}

fn activate(hwnd: HWND, hit: Hit) {
    let kind = match hit {
        Hit::Capsule => EventKind::Capsule,
        Hit::InlineInput(mode) => {
            activate_inline_input(hwnd, mode);
            return;
        }
        Hit::SearchClear => {
            // SAFETY: 清空子 `EDIT` 与查询词后释放 `state` 借用，再发送事件与重绘。
            let page = unsafe {
                state(hwnd).map(|s| {
                    s.view.search_query.clear();
                    s.offset = 0;
                    if let Some(edit) = s.composer {
                        let _ = SetWindowTextW(edit, w!(""));
                    }
                    s.view.page_id.clone()
                })
            };
            if let Some(page) = page {
                emit(
                    hwnd,
                    EventKind::SearchQuery {
                        page,
                        query: String::new(),
                    },
                );
            }
            invalidate(hwnd);
            return;
        }
        Hit::FolderCommand(command) => {
            folder::send(hwnd, command);
            return;
        }
        Hit::FolderGroup(name) => {
            // SAFETY: UI 线程独占切换分组折叠状态。
            unsafe {
                if let Some(s) = state(hwnd) {
                    if !s.view.collapsed.remove(&name) {
                        s.view.collapsed.insert(name);
                    }
                }
            }
            invalidate(hwnd);
            return;
        }
        Hit::AiScroll(message, region, offset) => {
            // SAFETY: UI 线程独占更新聊天块局部滚动偏移。
            unsafe {
                if let Some(s) = state(hwnd) {
                    s.view
                        .chat_offsets
                        .entry(message)
                        .or_default()
                        .insert(region, offset as f32);
                }
            }
            invalidate(hwnd);
            return;
        }
        Hit::AiComposer => {
            // SAFETY: 先取出 `edit` 句柄结束 `State` 借用，再请求键盘焦点。
            unsafe {
                if let Some(edit) = state(hwnd).and_then(|s| s.composer) {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(edit));
                }
            }
            return;
        }
        Hit::AiLink(url) => {
            if url.starts_with("https://") || url.starts_with("http://") {
                platform::open_external(&url);
            }
            return;
        }
        Hit::AiCopy(value) => {
            platform::copy_to_clipboard(&value);
            return;
        }
        Hit::WidgetScroll(node, delta) => {
            // SAFETY: UI 线程独占更新数据组件翻页偏移。
            unsafe {
                if let Some(s) = state(hwnd) {
                    let max = s
                        .view
                        .widget_rows
                        .get(&node)
                        .map_or(0, |rows| rows.len().saturating_sub(1));
                    let offset = s.view.widget_offsets.entry(node).or_default();
                    *offset = if delta > 0 {
                        offset.saturating_add(3).min(max)
                    } else {
                        offset.saturating_sub(3)
                    };
                }
            }
            invalidate(hwnd);
            return;
        }
        Hit::WidgetRow(node, row) => EventKind::WidgetRow(node, row),
        Hit::WidgetRowToggle(node, row) => EventKind::WidgetRowToggle(node, row),
        Hit::Timer(reset) => EventKind::Timer(reset),
        Hit::Widget(id, trigger) => EventKind::Widget(id, trigger),
        Hit::AiSend => {
            widgets::send(hwnd);
            return;
        }
        Hit::AiHistory => {
            widgets::history(hwnd);
            return;
        }
        Hit::Manage => EventKind::Manage,
        Hit::Hide => EventKind::Hide,
        Hit::Lock => EventKind::Lock,
        Hit::Pin => EventKind::Pin,
        Hit::Undock => {
            dock::toggle_suspended(hwnd);
            return;
        }
        Hit::TreeToggle(path) => {
            // SAFETY: UI 线程独占切换文件树目录展开状态。
            unsafe {
                if let Some(s) = state(hwnd) {
                    tree::toggle(s, &path);
                }
            }
            invalidate(hwnd);
            return;
        }
        Hit::TreeOpen(path) => EventKind::TreeOpen(path),
        Hit::TabScroll(delta) => {
            // SAFETY: UI 线程独占滚动顶部导航标签栏。
            unsafe {
                if let Some(s) = state(hwnd) {
                    navigation::scroll(&s.spec, &mut s.view, area(hwnd), delta);
                }
            }
            invalidate(hwnd);
            return;
        }
        Hit::CalendarExpanded => EventKind::CalendarExpanded,
        Hit::Month(delta) => {
            // SAFETY: UI 线程独占切换月历偏移。
            unsafe {
                if let Some(s) = state(hwnd) {
                    s.view.month_offset = (s.view.month_offset + delta).clamp(-1200, 1200);
                    s.offset = 0;
                }
            }
            invalidate(hwnd);
            return;
        }
        Hit::Folder(path) => {
            // SAFETY: UI 线程独占切换文件夹折叠状态。
            unsafe {
                if let Some(s) = state(hwnd) {
                    if !s.view.collapsed.remove(&path) {
                        s.view.collapsed.insert(path);
                    }
                }
            }
            invalidate(hwnd);
            return;
        }
        Hit::Page(id) => EventKind::Page(id),
        Hit::Open => EventKind::Open,
        Hit::Row(row, toggle) => {
            // SAFETY: 只读探测是否命中行内速记栏入口。
            let inline_capture = unsafe {
                state(hwnd).is_some_and(|s| {
                    !toggle
                        && matches!(row.as_str(), "quick-note:capture" | "inbox:capture")
                        && utility_views::has_quick_note_bar(&s.spec, &s.view)
                })
            };
            if inline_capture {
                activate_inline_input(hwnd, InputMode::QuickNote);
                return;
            }
            // SAFETY: 短暂读取当前 `page_id` 后释放借用。
            let Some(page) = (unsafe { state(hwnd).map(|s| s.view.page_id.clone()) }) else {
                return;
            };
            EventKind::Row { page, row, toggle }
        }
        Hit::Previous | Hit::Next => {
            let a = area(hwnd);
            // SAFETY: UI 线程独占更新列表翻页偏移。
            unsafe {
                if let Some(s) = state(hwnd) {
                    let capacity = (a.height() * 0.8) as usize;
                    let max = painting::scroll_max(&s.spec, &s.view, a);
                    s.offset = if hit == Hit::Previous {
                        s.offset.saturating_sub(capacity)
                    } else {
                        (s.offset + capacity).min(max)
                    };
                }
            }
            invalidate(hwnd);
            return;
        }
    };
    emit(hwnd, kind);
}
