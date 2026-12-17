//! C-008 指针 / 命中路由：所有画出来的 chrome 命中 → `ChromeAction` → `apply_chrome_action`。
//!
//! 分层：
//! - `chrome_action_at`：纯读（不加锁地读 Runtime）→ 命中分类；
//! - `apply_chrome_action`：唯一改状态的入口；
//! - `PointerFollowup`：要回到 `with_runtime` 闭包外做的事（modal / 关 tab 闸门 / embed 对话框）。

use crate::platform_macos::actions::{self, ChromeAction};
use crate::platform_macos::pages::{self, PageHit, PageRowAction};
use crate::platform_macos::tabs::{MainView, PageKind};
use crate::platform_macos::{CursorKind, ResizeDrag, Runtime};
use crate::ui::chrome::{
    RightPanel, MIN_EDITOR_WIDTH, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH,
};
use crate::ui::doc_lens::DocLens;
use crate::ui::layout::{NodeKey, Rect};

/// 指针点击后要在 `with_runtime` 闭包之外做的事（对话框会重入 `with_runtime`）。
pub enum PointerFollowup {
    OpenEmbedSource {
        from_slide: bool,
        range: std::ops::Range<usize>,
    },
    CloseTab(usize),
    /// C-008：选工作区文件夹（Welcome 的打开/新建；sidebar 的 Title）。
    ChooseFolder,
    /// C-008：选文件（tab bar 的 `+`；Home 的导入文件）。
    ChooseFile,
}

fn current_shift() -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEventModifierFlags};
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let app = NSApplication::sharedApplication(mtm);
    app.currentEvent().is_some_and(|event| {
        event
            .modifierFlags()
            .contains(NSEventModifierFlags::Shift)
    })
}

impl Runtime {
    // ------------------------------------------------------------------
    // 顶层分派
    // ------------------------------------------------------------------

    /// 顶层按下分派。返回 `Some` 时调用方要在闭包外做后续（对话框 / 关 tab 闸门）。
    pub fn pointer_down(&mut self, x: f32, y: f32) -> Option<PointerFollowup> {
        let (width, height) = self.viewport_size();
        // C-016: the top filename title is an inline edit field. A click inside
        // places its cursor (source `title_editing.field.click`); any click
        // outside first commits, exactly like source `pointer_click.rs:150`.
        if self.title_edit.is_some() {
            let chrome = self.build_chrome(width, height);
            let editor = chrome.tree.rect(chrome.editor);
            let title_rect = self
                .active_tab()
                .map(|tab| tab.pane.title_rect(editor, tab.scroll))
                .unwrap_or(crate::ui::layout::Rect::ZERO);
            if title_rect.contains(x, y) {
                if let Some(edit) = self.title_edit.as_mut() {
                    edit.field.click(x - title_rect.left, current_shift());
                    edit.error.clear();
                }
                self.dirty = true;
                return None;
            }
            if !self.commit_title_edit() {
                self.dirty = true;
                return None;
            }
        }
        // 0) 命令面板 overlay 盖在最上面。
        if self.command.is_some() {
            let followup = self.command_click(x, y, width, height);
            self.dirty = true;
            return followup;
        }
        // 1) 独立 `.html` 互动页仍是整窗渲染（旧路，无 chrome）：点击直接给页面。
        if self.main_view == MainView::Editor && self.interactive_page.is_some() {
            self.interactive_press(x, y);
            self.dirty = true;
            return None;
        }
        // 2) 独立页（#40）。
        if let MainView::Page(page) = self.main_view {
            // C-010 #45：Page 也有导航轨。先按实际布局命中它，走与 Home /
            // Editor 相同的 Nav → apply_nav_hit 链；只有不是导航的点击才交给
            // 页面正文，不能把整个 chrome_action_at 对 Page 放开。
            let chrome = self.build_chrome(width, height);
            let nav_area = chrome.tree.rect(chrome.navigation);
            if nav_area.contains(x, y) {
                let (_parts, layout) = self.nav_layout(nav_area);
                if let Some(action) = layout.hit(x, y).and_then(actions::nav_action) {
                    let followup = self.apply_chrome_action(action);
                    self.dirty = true;
                    return followup;
                }
            }
            if page == PageKind::Graph {
                let chrome = self.build_chrome(width, height);
                let area = chrome.tree.rect(chrome.editor);
                if pages::back_rect(area).contains(x, y) {
                    self.close_page();
                    self.dirty = true;
                    return None;
                }
                let changed = self.graph_click(x, y);
                self.dirty |= changed;
                return None;
            }
            let followup = self.page_click(page, x, y, width, height);
            self.dirty = true;
            return followup;
        }
        // 3) chrome 命中 → 统一 action。
        if let Some(action) = self.chrome_action_at(x, y, width, height) {
            let followup = self.apply_chrome_action(action);
            self.dirty = true;
            return followup;
        }
        // #42：冲突条盖在 editor 顶端；真实按钮先于正文 / 嵌入命中，条内空白也吃掉，
        // 不让点击穿透去移动光标。
        if let Some(layout) = self.conflict_bar_layout(width, height) {
            if let Some(action) = layout.hit(x, y) {
                if let Some(index) = self.active {
                    let _ = match action {
                        crate::platform_macos::conflict_bar::ConflictAction::UseDisk => {
                            crate::platform_macos::save::resolve_conflict_use_disk(self, index)
                        }
                        crate::platform_macos::conflict_bar::ConflictAction::UseLocal => {
                            crate::platform_macos::save::resolve_conflict_use_local(self, index)
                        }
                    };
                }
                self.conflict_hover = None;
                self.dirty = true;
                return None;
            }
            if layout.bar.contains(x, y) {
                self.dirty = true;
                return None;
            }
        }
        // 4) Editor 的主内容（正文 / 互动块 / 大纲 body）。
        if self.main_view == MainView::Editor {
            let followup = self.editor_content_click(x, y, width, height);
            self.dirty = true;
            return followup;
        }
        None
    }

    /// #42：当前 active tab 有冲突时，editor 顶部冲突条的几何（无副作用）。
    fn conflict_bar_layout(
        &self,
        width: f32,
        height: f32,
    ) -> Option<crate::platform_macos::conflict_bar::ConflictBarLayout> {
        if self.main_view != MainView::Editor || self.interactive_page.is_some() {
            return None;
        }
        if !self.active_tab().is_some_and(|tab| tab.conflict) {
            return None;
        }
        let chrome = self.build_chrome(width, height);
        crate::platform_macos::conflict_bar::layout(chrome.tree.rect(chrome.editor))
    }

    /// 当前 Home 布局在 (x,y) 的动作（无副作用，C-007 沿用）。
    pub fn home_action_at(
        &self,
        area: Rect,
        x: f32,
        y: f32,
    ) -> Option<crate::ui::home::Action> {
        let snapshot = self.home_snapshot.as_ref()?;
        let layout = crate::ui::home::layout_with_dashboard(
            Some(&snapshot.analytics),
            &snapshot.dashboard,
            area,
        );
        layout.hit(x, y, self.home_scroll)
    }

    /// 当前坐标命中的 chrome 动作（`None` = 没命中 / 命中但置灰 / 属于主内容）。
    pub fn chrome_action_at(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Option<ChromeAction> {
        match self.main_view {
            MainView::Welcome => self
                .welcome_hit_at(width, height, x, y)
                .and_then(actions::welcome_action),
            MainView::Home => self.home_chrome_action_at(x, y, width, height),
            MainView::Editor => {
                let chrome = self.build_chrome(width, height);
                let cs = self.chrome_state();
                self.editor_chrome_action_at(&chrome, &cs, x, y, width, height)
            }
            MainView::Page(_) => None,
        }
    }

    fn home_chrome_action_at(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Option<ChromeAction> {
        let chrome = self.build_chrome(width, height);
        // nav rail
        let nav_area = chrome.tree.rect(chrome.navigation);
        if nav_area.contains(x, y) {
            let (_parts, layout) = self.nav_layout(nav_area);
            return layout.hit(x, y).and_then(actions::nav_action);
        }
        // home dashboard content
        let area = chrome.tree.rect(chrome.editor);
        if !area.contains(x, y) {
            return None;
        }
        self.home_action_at(area, x, y)
            .and_then(actions::home_action)
    }

    fn editor_chrome_action_at(
        &self,
        chrome: &crate::ui::chrome::Chrome,
        cs: &crate::ui::chrome::ChromeState,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Option<ChromeAction> {
        // 1) resize 三边（先判，免得顺带触发底下的拖拽）
        if let Some(key) = chrome.hit(x, y) {
            let edge = match key {
                NodeKey::NavigationResize => {
                    Some(chrome.tree.rect(chrome.navigation).right)
                }
                NodeKey::SidebarResize => Some(chrome.tree.rect(chrome.sidebar).right),
                NodeKey::RightSidebarResize => {
                    Some(chrome.tree.rect(chrome.right_sidebar).left)
                }
                _ => None,
            };
            if let Some(edge) = edge {
                return Some(ChromeAction::Resize {
                    key,
                    grab_offset: x - edge,
                });
            }
        }
        // 2) navigation rail
        let nav_area = chrome.tree.rect(chrome.navigation);
        if nav_area.contains(x, y) {
            let (_parts, layout) = self.nav_layout(nav_area);
            return layout.hit(x, y).and_then(actions::nav_action);
        }
        // 3) sidebar file tree
        if !chrome.tree.is_hidden(chrome.sidebar) {
            let area = chrome.tree.rect(chrome.sidebar);
            if area.contains(x, y) {
                if let Some((_rows, layout)) = self.sidebar_layout(area) {
                    return layout.hit(x, y).and_then(actions::sidebar_action);
                }
                return None;
            }
        }
        // 4) tab bar
        if !chrome.tree.is_hidden(chrome.tab_bar) {
            let area = chrome.tree.rect(chrome.tab_bar);
            if area.contains(x, y) {
                if let Some(hit) = self.tab_bar_hit(area, x, y) {
                    return actions::tab_action(hit);
                }
                if crate::ui::tab_bar::new_tab_button_rect(area).contains(x, y) {
                    return Some(ChromeAction::NewTab);
                }
                return None;
            }
        }
        // 5) right sidebar toolbar（body 留给 editor_content_click 的 outline 点击）
        if !chrome.tree.is_hidden(chrome.right_sidebar) {
            if let Some(panel) = chrome.toolbar_button_hit(cs, x, y) {
                return actions::right_panel_hit(panel);
            }
        }
        let _ = (width, height);
        None
    }

    // ------------------------------------------------------------------
    // 执行动作（唯一副作用入口）
    // ------------------------------------------------------------------

    pub fn apply_chrome_action(&mut self, action: ChromeAction) -> Option<PointerFollowup> {
        match action {
            ChromeAction::Welcome(hit) => self.apply_welcome_hit(hit),
            ChromeAction::Nav(hit) => {
                self.apply_nav_hit(hit);
                None
            }
            ChromeAction::Sidebar(hit) => self.apply_sidebar_hit(hit),
            ChromeAction::Tab(hit) => match hit {
                crate::ui::tab_bar::Hit::Select(index) => {
                    self.switch_tab(index);
                    None
                }
                crate::ui::tab_bar::Hit::Close(index) => {
                    Some(PointerFollowup::CloseTab(index))
                }
                crate::ui::tab_bar::Hit::Unpin(_) => None,
            },
            ChromeAction::NewTab => Some(PointerFollowup::ChooseFile),
            ChromeAction::Home(action) => self.apply_home_hit(action),
            ChromeAction::Toolbar(panel) => {
                if panel == RightPanel::Outline {
                    self.outline_visible = !self.outline_visible;
                }
                None
            }
            ChromeAction::Resize { key, grab_offset } => {
                self.resize_drag = Some(ResizeDrag { key, grab_offset });
                None
            }
        }
    }

    fn apply_welcome_hit(
        &mut self,
        hit: crate::ui::welcome::WelcomeHit,
    ) -> Option<PointerFollowup> {
        use crate::ui::welcome::WelcomeHit;
        match hit {
            WelcomeHit::NewWorkspace | WelcomeHit::OpenFolder => {
                return Some(PointerFollowup::ChooseFolder);
            }
            WelcomeHit::RecentWorkspace(index) => {
                let Some(path) = self.recent.get(index).cloned() else {
                    return None;
                };
                if path.is_dir() {
                    self.open_workspace(&path);
                }
            }
            WelcomeHit::ThemeLight => self.dark = false,
            WelcomeHit::ThemeDark => self.dark = true,
            WelcomeHit::OpenSample => self.open_sample_workspace(),
            WelcomeHit::RefreshAgents => {
                self.welcome_agents = actions::detect_local_cli_agents();
            }
        }
        None
    }

    fn apply_nav_hit(&mut self, hit: crate::ui::navigation::NavHit) {
        use crate::ui::navigation::{NavHit, NavItem};
        match hit {
            NavHit::Collapse => {
                let current = self.nav_collapsed_effective();
                self.nav_collapsed = Some(!current);
            }
            NavHit::Search => self.open_command_palette(),
            NavHit::Settings => self.open_page(PageKind::Settings),
            NavHit::Item(NavItem::Home) => self.show_home(),
            NavHit::Item(item) => match item {
                NavItem::Inbox => self.open_page(PageKind::Inbox),
                NavItem::Favorites => self.open_page(PageKind::Favorites),
                NavItem::Schedule => self.open_page(PageKind::Schedule),
                NavItem::Recent => self.open_page(PageKind::Recent),
                NavItem::Graph => self.open_page(PageKind::Graph),
                NavItem::Templates => self.open_page(PageKind::Templates),
                NavItem::Knowledge => self.show_editor_if_tabs(),
                // 置灰项：`nav_action` 已经拦掉，不该到这里。
                _ => {}
            },
            NavHit::TypeHeader(_) => {
                self.nav_type_expanded = !self.nav_type_expanded;
            }
            NavHit::TypeIcon(_) => self.show_editor_if_tabs(),
            NavHit::Library(_) => self.show_editor_if_tabs(),
            _ => {}
        }
    }

    fn apply_sidebar_hit(
        &mut self,
        hit: crate::ui::sidebar::SidebarHit,
    ) -> Option<PointerFollowup> {
        use crate::ui::sidebar::SidebarHit;
        match hit {
            SidebarHit::Title => return Some(PointerFollowup::ChooseFolder),
            SidebarHit::ExpandAll => self.toggle_expand_all(),
            SidebarHit::Refresh => self.refresh_workspace_files(),
            SidebarHit::Search => {
                self.sidebar_search_focused = true;
            }
            SidebarHit::SearchClear => {
                self.sidebar_search.set_text("");
                self.sidebar_search_focused = false;
            }
            SidebarHit::Row(index) | SidebarHit::RowChevron(index) => {
                let rows = self.sidebar_rows();
                let Some(row) = rows.get(index) else {
                    return None;
                };
                let path = row.path.clone();
                let is_dir = row.is_dir;
                if is_dir {
                    if self.sidebar_expanded.contains(&path) {
                        self.sidebar_expanded.remove(&path);
                    } else {
                        self.sidebar_expanded.insert(path);
                    }
                    let dirs: Vec<std::path::PathBuf> = rows
                        .iter()
                        .filter(|row| row.is_dir)
                        .map(|row| row.path.clone())
                        .collect();
                    self.sidebar_all_expanded = !dirs.is_empty()
                        && dirs.iter().all(|dir| self.sidebar_expanded.contains(dir));
                } else {
                    self.open_path(&path);
                }
            }
            SidebarHit::Blank => {
                self.sidebar_search_focused = false;
            }
            _ => {}
        }
        None
    }

    fn apply_home_hit(
        &mut self,
        action: crate::ui::home::Action,
    ) -> Option<PointerFollowup> {
        use crate::ui::home::Action;
        match action {
            Action::OpenRecent(index) => {
                let path = self.home_snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .dashboard
                        .recent_documents
                        .get(index)
                        .map(|doc| doc.path.clone())
                });
                if let Some(path) = path {
                    self.open_path(&path);
                }
            }
            Action::OpenFavorite(index) => {
                let path = self.home_snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .dashboard
                        .favorite_documents
                        .get(index)
                        .map(|doc| doc.path.clone())
                });
                if let Some(path) = path {
                    self.open_path(&path);
                }
            }
            Action::NewNote => {
                self.create_new_note();
            }
            Action::ImportFile => return Some(PointerFollowup::ChooseFile),
            Action::NewJournal | Action::OpenJournal => self.open_daily_note_today(),
            Action::OpenDailyNote(date) => {
                if let Ok(date) = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d") {
                    self.open_daily_note(date);
                }
            }
            Action::Capture | Action::OpenInbox => self.open_page(PageKind::Inbox),
            Action::OpenRecentView => self.open_page(PageKind::Recent),
            Action::OpenFavoritesView => self.open_page(PageKind::Favorites),
            Action::OpenSchedule => self.open_page(PageKind::Schedule),
            Action::OpenTemplates => self.open_page(PageKind::Templates),
            Action::OpenIsolatedGraph | Action::OpenGraphNode(_) => {
                self.open_page(PageKind::Graph)
            }
            Action::OpenLibraries | Action::OpenLibrary(_) => self.show_editor_if_tabs(),
            // 置灰项：`home_action` 已经拦掉。
            _ => {}
        }
        None
    }

    // ------------------------------------------------------------------
    // 独立页（#40）的点击
    // ------------------------------------------------------------------

    fn page_click(
        &mut self,
        page: PageKind,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Option<PointerFollowup> {
        let chrome = self.build_chrome(width, height);
        let area = chrome.tree.rect(chrome.editor);
        match pages::hit(self, page, area, x, y) {
            Some(PageHit::Back) => {
                self.close_page();
            }
            Some(PageHit::Row(index)) => {
                let rows = pages::rows(self, page);
                if let Some(row) = rows.get(index) {
                    if let Some(action) = row.action.clone() {
                        self.apply_page_row_action(action);
                    }
                }
            }
            None => {}
        }
        None
    }

    fn apply_page_row_action(&mut self, action: PageRowAction) {
        match action {
            PageRowAction::OpenPath(path) => {
                self.open_path(&path);
            }
            PageRowAction::ToggleTheme => self.dark = !self.dark,
            PageRowAction::ToggleOutline => self.outline_visible = !self.outline_visible,
            PageRowAction::OpenPage(page) => self.open_page(page),
        }
    }

    /// 进独立页：记住来处（供 Esc / ← 返回），不动 tabs。
    pub fn open_page(&mut self, page: PageKind) {
        if !matches!(self.main_view, MainView::Page(_)) {
            self.page_return = Some(self.main_view);
        }
        self.main_view = MainView::Page(page);
        self.interactive_page = None;
        self.command = None;
        self.dirty = true;
        self.update_title();
    }

    /// 返回进入页前的位置（`page_return`）。不在页里 → false。
    pub fn close_page(&mut self) -> bool {
        if !matches!(self.main_view, MainView::Page(_)) {
            return false;
        }
        self.main_view = self.page_return.take().unwrap_or(MainView::Home);
        self.dirty = true;
        self.update_title();
        true
    }

    // ------------------------------------------------------------------
    // 拖拽（resize 三边 + 正文选区 + 互动块）
    // ------------------------------------------------------------------

    pub fn pointer_drag(&mut self, x: f32, y: f32) {
        if self.resize_drag.is_some() {
            self.update_resize_drag(x, y);
            self.dirty = true;
            return;
        }
        if self.graph_page_active() {
            if self.graph_drag(x, y) {
                self.dirty = true;
            }
            return;
        }
        if self.main_view != MainView::Editor {
            return;
        }
        if self.interactive_page.is_some() {
            self.interactive_drag(x, y);
            return;
        }
        // C-009 #37：导图空白处的拖动只平移视口（复用 State::pan_by）。
        let (width, height) = self.viewport_size();
        if self.active_tab().is_some_and(|tab| tab.lens == DocLens::MindMap) {
            let editor = self.editor_area(width, height);
            if let Some(index) = self.active {
                let changed = self.tabs[index].mindmap.as_mut().is_some_and(|state| {
                    let Some((sx, sy)) = state.dragging else {
                        return false;
                    };
                    let moved = state.pan_by(x - sx, y - sy);
                    if moved {
                        state.dragging = Some((x, y));
                    }
                    moved
                });
                if changed {
                    self.dirty = true;
                }
            }
            let _ = editor;
            return;
        }
        // 先给互动块（演示 / 文稿）。
        if self.document_pointer_drag(x, y) {
            return;
        }
        let area = self.editor_area(width, height);
        if !area.contains(x, y) {
            return;
        }
        let Some(index) = self.active else { return };
        if self.tabs[index].lens != DocLens::Manuscript {
            return;
        }
        let scroll = self.tabs[index].scroll;
        {
            let tab = &mut self.tabs[index];
            tab.pane
                .click(area, &mut tab.buffer, scroll, x, y, true);
        }
        self.scroll_caret_into_view();
    }

    fn update_resize_drag(&mut self, x: f32, _y: f32) {
        let Some(drag) = self.resize_drag else { return };
        let (window_width, window_height) = self.viewport_size();
        // C-010 #46：拖动的起点是当前真正的有效宽（不是可能被投影压过、
        // 仍留在偏好里的旧值）。三只柄都保留编辑器 300，并且增长时不能
        // 挤掉 / 缩掉此刻仍可见的其它面板；要腾空间由用户先关面板或拉大窗。
        let chrome = self.build_chrome(window_width, window_height);
        let navigation = chrome.tree.rect(chrome.navigation).width();
        let sidebar = chrome.tree.rect(chrome.sidebar).width();
        let right_sidebar = chrome.tree.rect(chrome.right_sidebar).width();
        let tokens = crate::ui::theme::tokens();
        match drag.key {
            NodeKey::NavigationResize => {
                let fit = (window_width - sidebar - right_sidebar - MIN_EDITOR_WIDTH).max(0.0);
                let upper = tokens.clamps.navigation_max.min(fit);
                let lower = tokens.clamps.navigation_min;
                if upper < lower {
                    return;
                }
                self.navigation_width = (x - drag.grab_offset).clamp(lower, upper);
            }
            NodeKey::SidebarResize => {
                let fit =
                    (window_width - navigation - right_sidebar - MIN_EDITOR_WIDTH).max(0.0);
                let upper = SIDEBAR_MAX_WIDTH.min(fit);
                if upper < SIDEBAR_MIN_WIDTH {
                    return;
                }
                let requested = x - drag.grab_offset - navigation;
                self.sidebar_width = requested.clamp(SIDEBAR_MIN_WIDTH, upper);
            }
            NodeKey::RightSidebarResize => {
                let left = x - drag.grab_offset;
                let requested = window_width - left;
                let fit = (window_width
                    - navigation
                    - sidebar
                    - MIN_EDITOR_WIDTH)
                    .max(0.0);
                let desired = tokens.clamps.ai_panel(requested, window_width).min(fit);
                if desired < tokens.clamps.ai_panel_min {
                    return;
                }
                self.ai_panel_width = desired;
            }
            _ => {}
        }
    }

    pub fn pointer_up(&mut self, x: f32, y: f32) {
        if self.resize_drag.take().is_some() {
            self.dirty = true;
            return;
        }
        if self.interactive_page.is_some() {
            self.interactive_release(x, y);
            return;
        }
        if self.graph_page_active() {
            self.dirty |= self.graph_pointer_up();
            return;
        }
        if let Some(index) = self.active {
            if let Some(state) = self.tabs[index].mindmap.as_mut() {
                state.dragging = None;
            }
        }
        self.document_pointer_release(x, y);
    }

    // ------------------------------------------------------------------
    // hover
    // ------------------------------------------------------------------

    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        let (width, height) = self.viewport_size();
        self.pointer_pos = Some((x, y));
        match self.main_view {
            MainView::Welcome => {
                let hit = self.welcome_hit_at(width, height, x, y);
                if hit != self.welcome_hover {
                    self.welcome_hover = hit;
                    self.dirty = true;
                }
                self.cursor_kind = if self.welcome_hover.is_some() {
                    CursorKind::Pointing
                } else {
                    CursorKind::Arrow
                };
            }
            MainView::Home => {
                let chrome = self.build_chrome(width, height);
                let area = chrome.tree.rect(chrome.editor);
                let index = if area.contains(x, y) {
                    self.home_snapshot.as_ref().and_then(|snapshot| {
                        let layout = crate::ui::home::layout_with_dashboard(
                            Some(&snapshot.analytics),
                            &snapshot.dashboard,
                            area,
                        );
                        let index = layout.hit_index(x, y, self.home_scroll);
                        match index {
                            Some(i)
                                if layout
                                    .action(i)
                                    .is_some_and(|a| actions::home_action_disabled(&a)) =>
                            {
                                None
                            }
                            other => other,
                        }
                    })
                } else {
                    None
                };
                if index != self.home_hover {
                    self.home_hover = index;
                    self.dirty = true;
                }
                // Home 的 nav rail 也要 hover。
                let nav_area = chrome.tree.rect(chrome.navigation);
                let nav_hit = if nav_area.contains(x, y) {
                    let (_parts, layout) = self.nav_layout(nav_area);
                    layout
                        .hit(x, y)
                        .filter(|hit| actions::nav_action(*hit).is_some())
                } else {
                    None
                };
                if nav_hit != self.nav_hover {
                    self.nav_hover = nav_hit;
                    self.dirty = true;
                }
                self.cursor_kind = if self.home_hover.is_some() || self.nav_hover.is_some() {
                    CursorKind::Pointing
                } else {
                    CursorKind::Arrow
                };
            }
            MainView::Editor => {
                if self.interactive_page.is_some() {
                    if self.interactive_hover_at(x, y) {
                        self.dirty = true;
                    }
                    return;
                }
                let chrome = self.build_chrome(width, height);
                let cs = self.chrome_state();
                let presentation = self.presentation_geometry(width, height);
                let deck_hover = presentation.as_ref().and_then(|geometry| geometry.deck.hit(x, y));
                if deck_hover != self.deck_hover {
                    self.deck_hover = deck_hover;
                    self.dirty = true;
                }
                let conflict_hover = self
                    .conflict_bar_layout(width, height)
                    .and_then(|layout| layout.hit(x, y));
                if conflict_hover != self.conflict_hover {
                    self.conflict_hover = conflict_hover;
                    self.dirty = true;
                }
                // tab bar（已有）
                let area = chrome.tree.rect(chrome.tab_bar);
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
                let hit = if chrome.tree.is_hidden(chrome.tab_bar) {
                    None
                } else {
                    crate::ui::tab_bar::hit(area, &tabs, false, x, y)
                };
                if crate::ui::tab_bar::set_pointer_hit(hit) {
                    self.dirty = true;
                }
                // nav rail
                let nav_area = chrome.tree.rect(chrome.navigation);
                let nav_hit = if nav_area.contains(x, y) {
                    let (_parts, layout) = self.nav_layout(nav_area);
                    layout
                        .hit(x, y)
                        .filter(|hit| actions::nav_action(*hit).is_some())
                } else {
                    None
                };
                if nav_hit != self.nav_hover {
                    self.nav_hover = nav_hit;
                    self.dirty = true;
                }
                // sidebar
                let (sidebar_hover, sidebar_row) = if !chrome.tree.is_hidden(chrome.sidebar)
                    && chrome.tree.rect(chrome.sidebar).contains(x, y)
                {
                    let area = chrome.tree.rect(chrome.sidebar);
                    match self
                        .sidebar_layout(area)
                        .and_then(|(_, layout)| layout.hit(x, y))
                    {
                        Some(hit) if actions::sidebar_action(hit).is_some() => match hit {
                            crate::ui::sidebar::SidebarHit::Row(i)
                            | crate::ui::sidebar::SidebarHit::RowChevron(i) => {
                                (None, Some(i))
                            }
                            other => (Some(other), None),
                        },
                        _ => (None, None),
                    }
                } else {
                    (None, None)
                };
                if sidebar_hover != self.sidebar_hover {
                    self.sidebar_hover = sidebar_hover;
                    self.dirty = true;
                }
                if sidebar_row != self.sidebar_hover_row {
                    self.sidebar_hover_row = sidebar_row;
                    self.dirty = true;
                }
                // right toolbar
                let toolbar_hover = if chrome.tree.is_hidden(chrome.right_sidebar) {
                    None
                } else {
                    chrome
                        .toolbar_button_hit(&cs, x, y)
                        .filter(|panel| !actions::right_panel_disabled(*panel))
                };
                if toolbar_hover != self.right_toolbar_hover {
                    self.right_toolbar_hover = toolbar_hover;
                    self.dirty = true;
                }
                // 互动块 hover（文稿 / 演示）
                if let Some(i) = self.active {
                    let tab = &self.tabs[i];
                    let changed = match tab.lens {
                        DocLens::Manuscript => tab.pane.embeds.hover(x, y),
                        DocLens::Presentation => tab
                            .slide_docs
                            .get(&tab.slide_index)
                            .is_some_and(|doc| doc.embeds.hover(x, y)),
                        DocLens::MindMap => false,
                    };
                    if changed {
                        self.dirty = true;
                    }
                }
                if let (Some(geometry), Some(index)) = (presentation.as_ref(), self.active) {
                    let now = std::time::Instant::now();
                    let tab = &mut self.tabs[index];
                    if tab.laser_enabled && geometry.stage.stage_rect.contains(x, y) {
                        let should_push = tab.laser_trail.last().is_none_or(|&(lx, ly, _)| {
                            (x - lx).hypot(y - ly) >= 2.0
                        });
                        if should_push {
                            tab.laser_trail.push((x, y, now));
                            while tab.laser_trail.len() > 64 {
                                tab.laser_trail.remove(0);
                            }
                            self.dirty = true;
                        }
                    }
                }
                // 光标：resize 边 → 左右调宽；可点 → 手型。
                let resize_hover = matches!(
                    chrome.hit(x, y),
                    Some(NodeKey::NavigationResize)
                        | Some(NodeKey::SidebarResize)
                        | Some(NodeKey::RightSidebarResize)
                );
                self.cursor_kind = if resize_hover {
                    CursorKind::ResizeHorizontal
                } else if hit.is_some()
                    || self.nav_hover.is_some()
                    || self.sidebar_hover.is_some()
                    || self.sidebar_hover_row.is_some()
                    || self.right_toolbar_hover.is_some()
                    || self.conflict_hover.is_some()
                    || self.deck_hover.is_some()
                {
                    CursorKind::Pointing
                } else {
                    CursorKind::Arrow
                };
            }
            MainView::Page(page) => {
                if page == PageKind::Graph {
                    self.dirty |= self.graph_hover(x, y);
                    self.cursor_kind = if self.workspace_graph.hit_test(x, y).is_some() {
                        CursorKind::Pointing
                    } else {
                        CursorKind::Arrow
                    };
                } else {
                    self.cursor_kind = CursorKind::Arrow;
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 导航 / 标题 / 原语（C-007 沿用）
    // ------------------------------------------------------------------

    pub fn switch_tab(&mut self, index: usize) {
        if index >= self.tabs.len() || self.active == Some(index) {
            return;
        }
        if let Some(old) = self.active {
            if let Some(tab) = self.tabs.get_mut(old) {
                tab.buffer.break_undo_group();
            }
        }
        self.tabs[index].buffer.break_undo_group();
        self.active = Some(index);
        self.main_view = MainView::Editor;
        self.page_return = None;
        self.command = None;
        self.interactive_page = None;
        self.dirty = true;
        self.update_title();
    }

    /// 点 tab 上的 ×：脏则先过闸门；关掉最后一个 tab → Home（工作区还在）。
    pub fn close_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        if self.tabs[index].buffer.dirty()
            && !crate::platform_macos::save::confirm_tab_close(index)
        {
            return false;
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = None;
            self.main_view = MainView::Home;
            self.page_return = None;
            self.interactive_page = None;
        } else if let Some(active) = self.active {
            self.active = Some(if index < active {
                active - 1
            } else if index == active {
                index.min(self.tabs.len() - 1)
            } else {
                active
            });
        }
        self.dirty = true;
        self.update_title();
        true
    }

    pub fn show_home(&mut self) {
        if self.workspace.is_some() {
            self.main_view = MainView::Home;
            self.page_return = None;
            self.command = None;
            self.interactive_page = None;
            self.dirty = true;
            self.update_title();
        }
    }

    pub fn show_editor_if_tabs(&mut self) {
        if self.active.is_some() {
            self.main_view = MainView::Editor;
            self.page_return = None;
            self.command = None;
            self.interactive_page = None;
            self.dirty = true;
            self.update_title();
        }
    }

    /// side bar 的 layout（返回 rows 与 layout，供点击把 index 映射回 path）。
    pub fn sidebar_layout(
        &self,
        area: Rect,
    ) -> Option<(Vec<crate::ui::tree_row::Row>, crate::ui::sidebar::SidebarLayout)> {
        let rows = self.sidebar_rows();
        let title = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let model = self.sidebar_model(&title, &rows, &self.sidebar_search);
        let layout = crate::ui::sidebar::layout(&model, area, self.sidebar_scroll);
        Some((rows, layout))
    }

    pub fn tab_bar_hit(&self, area: Rect, x: f32, y: f32) -> Option<crate::ui::tab_bar::Hit> {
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
        crate::ui::tab_bar::hit(area, &tabs, false, x, y)
    }

    /// 大纲点击（可选）：滚到该 heading 的 y。
    fn outline_click(&mut self, area: Rect, x: f32, y: f32) {
        let Some(index) = self.active else { return };
        let count = self.tabs[index].pane.headings().len();
        let Some(which) = crate::ui::outline::hit(area, count, 0, x, y) else {
            return;
        };
        if let Some(heading) = self.tabs[index].pane.headings().get(which) {
            let target = crate::ui::outline::scroll_target(heading);
            self.tabs[index].scroll = target.max(0.0);
            self.dirty = true;
        }
    }

    /// 读当前 tab 的查找到列表下标（暂未使用，保留供测试）。
    pub fn active_find_current(&self) -> Option<usize> {
        self.active_tab().and_then(|tab| tab.find.current)
    }

    // ------------------------------------------------------------------
    // 正文 / 互动块 / 大纲 body（原来的 editor_click 主干）
    // ------------------------------------------------------------------

    fn editor_content_click(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Option<PointerFollowup> {
        let chrome = self.build_chrome(width, height);
        let cs = self.chrome_state();
        // 右栏工具条：命中（含置灰）已经在 chrome_action_at 里处理；这里只挡一下。
        if chrome.toolbar_button_hit(&cs, x, y).is_some() {
            return None;
        }
        // 4) right sidebar body
        if !chrome.tree.is_hidden(chrome.right_sidebar) {
            let body = chrome.tree.rect(chrome.right_sidebar_body);
            if body.contains(x, y) {
                self.outline_click(body, x, y);
                return None;
            }
        }
        // 5) main content
        let editor = chrome.tree.rect(chrome.editor);
        if !editor.contains(x, y) {
            return None;
        }
        if self.interactive_page.is_some() {
            self.interactive_press(x, y);
            return None;
        }
        let Some(index) = self.active else { return None };
        let lens = self.tabs[index].lens;
        match lens {
            DocLens::Presentation => {
                let result = self.document_pointer_down(x, y);
                if let crate::platform_macos::PointerResult::Source(range) = result {
                    return Some(PointerFollowup::OpenEmbedSource {
                        from_slide: true,
                        range,
                    });
                }
            }
            DocLens::MindMap => {
                self.mindmap_press(editor, x, y);
            }
            DocLens::Manuscript => {
                // Source app/title.rs: click the filename title above the
                // Markdown body to edit the note's name inline.
                let title_rect = self.tabs[index]
                    .pane
                    .title_rect(editor, self.tabs[index].scroll);
                if title_rect.contains(x, y) && self.begin_title_edit() {
                    return None;
                }
                let result = self.document_pointer_down(x, y);
                match result {
                    crate::platform_macos::PointerResult::Source(range) => {
                        // 先把 document 快照与 buffer 对齐（对话框读 document.source 的块范围）。
                        {
                            let backend = self.session.backend.clone();
                            let tab = &mut self.tabs[index];
                            tab.sync_document_from_buffer(&backend);
                        }
                        return Some(PointerFollowup::OpenEmbedSource {
                            from_slide: false,
                            range,
                        });
                    }
                    crate::platform_macos::PointerResult::Consumed => {}
                    crate::platform_macos::PointerResult::Passed => {
                        let extend = current_shift();
                        let scroll = self.tabs[index].scroll;
                        let changed = {
                            let tab = &mut self.tabs[index];
                            let before = tab.buffer.selection();
                            tab.pane.click(
                                editor,
                                &mut tab.buffer,
                                scroll,
                                x,
                                y,
                                extend,
                            );
                            tab.buffer.selection() != before
                        };
                        if changed {
                            self.tabs[index].buffer.break_undo_group();
                        }
                        self.scroll_caret_into_view();
                        eprintln!(
                            "[inkcove] click at ({:.1},{:.1}) -> cursor {}",
                            x, y, self.tabs[index].buffer.cursor()
                        );
                    }
                }
            }
        }
        None
    }

    /// C-009 #37：导图只读视角的命中。编辑类按钮仍不接（本轮范围只有视角）。
    fn mindmap_press(&mut self, editor: Rect, x: f32, y: f32) -> bool {
        let Some(index) = self.active else {
            return false;
        };
        let Some(hit) = self.tabs[index].mindmap.as_ref().and_then(|state| {
            crate::ui::mindmap_view::layout(state, editor).hit(x, y)
        }) else {
            return false;
        };
        use crate::ui::mindmap_view::Hit;
        match hit {
            Hit::Surface => {
                if let Some(state) = self.tabs[index].mindmap.as_mut() {
                    state.dragging = Some((x, y));
                }
                true
            }
            Hit::ZoomIn | Hit::ZoomOut | Hit::ResetZoom | Hit::FitContent => {
                let (cx, cy) = ((editor.left + editor.right) * 0.5, (editor.top + editor.bottom) * 0.5);
                let changed = self.tabs[index].mindmap.as_mut().is_some_and(|state| match hit {
                    Hit::ZoomIn => state.zoom_at(editor, cx, cy, 1.2),
                    Hit::ZoomOut => state.zoom_at(editor, cx, cy, 1.0 / 1.2),
                    Hit::ResetZoom => state.reset_view(),
                    Hit::FitContent => state.fit_to_content(editor),
                    _ => false,
                });
                if changed {
                    self.dirty = true;
                }
                true
            }
            _ => false,
        }
    }

    // ------------------------------------------------------------------
    // 命令面板 overlay（C-008）
    // ------------------------------------------------------------------

    pub fn open_command_palette(&mut self) {
        use crate::ui::command::{CommandAction, COMMANDS};
        let mut state = crate::ui::command::State::new(crate::ui::command::Mode::Commands);
        state.disabled = COMMANDS
            .iter()
            .map(|c| c.action)
            .filter(|action| !actions::command_action_enabled(*action))
            .collect::<Vec<CommandAction>>();
        self.command = Some(state);
        self.dirty = true;
    }

    pub fn close_command_palette(&mut self) {
        if self.command.take().is_some() {
            self.dirty = true;
        }
    }

    fn command_filtered(&self) -> Vec<usize> {
        let Some(state) = self.command.as_ref() else {
            return Vec::new();
        };
        crate::ui::command::filter_all(state.query.text(), &state.extra)
    }

    fn command_click(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Option<PointerFollowup> {
        use crate::ui::command::Hit;
        let layout = {
            let Some(state) = self.command.as_ref() else {
                return None;
            };
            crate::ui::command::layout(
                crate::ui::layout::Rect::from_size(0.0, 0.0, width, height),
                state,
            )
        };
        match layout.hit(x, y) {
            Hit::Backdrop => self.close_command_palette(),
            Hit::Row(index) => {
                if let Some(state) = self.command.as_mut() {
                    state.selected = index;
                }
                self.command_run_selected();
            }
            Hit::Inside | Hit::Input => {}
        }
        None
    }

    /// ↑↓：跳过置灰命令。
    pub fn command_move(&mut self, delta: i32) {
        let list = self.command_filtered();
        let Some(state) = self.command.as_mut() else {
            return;
        };
        if list.is_empty() {
            return;
        }
        let n = list.len() as i32;
        let mut index = (state.selected.min(list.len() - 1)) as i32;
        for _ in 0..list.len() {
            index = (index + delta).rem_euclid(n);
            let ci = list[index as usize];
            if ci >= crate::ui::command::COMMANDS.len()
                || actions::command_action_enabled(crate::ui::command::COMMANDS[ci].action)
            {
                break;
            }
        }
        state.selected = index as usize;
        self.dirty = true;
    }

    pub fn command_run_selected(&mut self) {
        use crate::ui::command::COMMANDS;
        let selected = {
            let Some(state) = self.command.as_ref() else {
                return;
            };
            let list = crate::ui::command::filter_all(state.query.text(), &state.extra);
            list.get(state.selected).copied()
        };
        let Some(ci) = selected else { return };
        if ci >= COMMANDS.len() {
            return;
        }
        let action = COMMANDS[ci].action;
        if !actions::command_action_enabled(action) {
            return;
        }
        self.command = None;
        self.apply_command_action(action);
        self.dirty = true;
    }

    fn apply_command_action(&mut self, action: crate::ui::command::CommandAction) {
        use crate::ui::command::CommandAction;
        match action {
            CommandAction::NewFile => {
                self.create_new_note();
            }
            CommandAction::ToggleTheme => self.dark = !self.dark,
            CommandAction::GoHome => self.show_home(),
            CommandAction::GoSchedule => self.open_page(PageKind::Schedule),
            CommandAction::GoInbox => self.open_page(PageKind::Inbox),
            CommandAction::GoGraph => self.open_page(PageKind::Graph),
            CommandAction::GoTemplates => self.open_page(PageKind::Templates),
            CommandAction::Settings => self.open_page(PageKind::Settings),
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // 小工具：新建笔记 / 今日日记 / 示例工作区 / 刷新树 / 全展开
    // ------------------------------------------------------------------

    fn create_new_note(&mut self) {
        let Some(root) = self.workspace.clone() else {
            return;
        };
        for n in 1..=999usize {
            let name = if n == 1 {
                "未命名.md".to_owned()
            } else {
                format!("未命名 {n}.md")
            };
            let path = root.join(&name);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => {
                    if !self.files.contains(&path) {
                        self.files.push(path.clone());
                        self.files.sort();
                        self.files.dedup();
                    }
                    self.rebuild_files_menu();
                    self.home_snapshot = None;
                    self.open_path(&path);
                    return;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    eprintln!("[inkcove] new note failed: {error}");
                    return;
                }
            }
        }
    }

    fn open_daily_note_today(&mut self) {
        self.open_daily_note(chrono::Local::now().date_naive());
    }

    fn open_daily_note(&mut self, date: chrono::NaiveDate) {
        let Some(root) = self.workspace.clone() else {
            return;
        };
        let path =
            mochi_core::capture::triage::resolve_daily_note_path_with_extension(&root, date, ".md");
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                let rendered =
                    mochi_core::templates::TemplateService::new(&root).render_daily_note(date);
                let _ = file.write_all(rendered.as_bytes());
                if !self.files.contains(&path) {
                    self.files.push(path.clone());
                    self.files.sort();
                    self.files.dedup();
                }
                self.rebuild_files_menu();
                self.home_snapshot = None;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                eprintln!("[inkcove] daily note failed: {error}");
                return;
            }
        }
        self.open_path(&path);
    }

    fn open_sample_workspace(&mut self) {
        let state = crate::platform_macos::host::state_path();
        let base = state
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join("sample");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let write_new = |name: &str, body: &str| {
            let path = dir.join(name);
            if !path.exists() {
                let _ = std::fs::write(&path, body);
            }
        };
        let welcome_name = mochi_i18n::text("onboarding.sample.welcome.name").to_owned();
        let welcome_body = mochi_i18n::message(
            "onboarding.sample.welcome.body",
            &[("quick_open", "⇧⌘P".to_owned())],
        );
        write_new(&welcome_name, &welcome_body);
        for (name_key, body_key) in [
            ("onboarding.sample.links.name", "onboarding.sample.links.body"),
            ("onboarding.sample.tasks.name", "onboarding.sample.tasks.body"),
            (
                "onboarding.sample.assistant.name",
                "onboarding.sample.assistant.body",
            ),
        ] {
            let name = mochi_i18n::text(name_key).to_owned();
            let body = mochi_i18n::text(body_key).to_owned();
            write_new(&name, &body);
        }
        self.open_workspace(&dir);
        let welcome_path = dir.join(&welcome_name);
        if welcome_path.is_file() {
            self.open_path(&welcome_path);
        }
    }

    pub(crate) fn refresh_workspace_files(&mut self) {
        let Some(dir) = self.workspace.clone() else {
            return;
        };
        let mut files = Vec::new();
        super::collect_documents(&dir, 0, &mut files);
        files.sort();
        files.dedup();
        files.truncate(200);
        self.files = files;
        self.rebuild_files_menu();
        self.home_snapshot = None;
        self.workspace_graph.loaded = false;
        self.dirty = true;
    }

    fn toggle_expand_all(&mut self) {
        if self.sidebar_all_expanded {
            self.sidebar_expanded.clear();
            self.sidebar_all_expanded = false;
        } else {
            let dirs: Vec<std::path::PathBuf> = self
                .sidebar_rows()
                .into_iter()
                .filter(|row| row.is_dir)
                .map(|row| row.path)
                .collect();
            for dir in dirs {
                self.sidebar_expanded.insert(dir);
            }
            self.sidebar_all_expanded = true;
        }
        self.dirty = true;
    }
}
