//! 互动页面标签的指针、键盘、滚轮与计时器调度。
//!
//! 只有活动标签里的页面会被调度；切到其他标签后计时器自然停止，回来时继续。
use super::*;
use crate::ui::interactive;

fn arm_deadline(
    now: std::time::Instant,
    delay: Option<u32>,
    armed: &mut Option<std::time::Instant>,
) -> Option<u32> {
    let delay = delay?;
    let due = now + std::time::Duration::from_millis(u64::from(delay));
    // Repeated paints must not restart a timer whose deadline is already earlier.
    // A millisecond tolerates rounding of the same JS deadline to whole milliseconds.
    if armed.is_some_and(|previous| due + std::time::Duration::from_millis(1) >= previous) {
        return None;
    }
    *armed = Some(due);
    Some(delay)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_state(text: &str) -> interactive::State {
        let state = interactive::State::from_source(
            Path::new("timer.html"),
            &format!("<p id=out>before</p><script>setTimeout(() => document.getElementById('out').textContent = '{text}', 0);</script>"),
        );
        state.paint(
            &mut crate::ui::draw::DrawList::new(),
            Rect::new(0.0, 0.0, 600.0, 400.0),
            None,
            &crate::ui::theme::configured_palette(false),
        );
        state
    }

    #[test]
    fn repeated_paints_keep_the_earliest_armed_deadline() {
        let start = std::time::Instant::now();
        let mut armed = None;
        assert_eq!(arm_deadline(start, Some(16), &mut armed), Some(16));
        for elapsed in 1..16 {
            assert_eq!(
                arm_deadline(
                    start + std::time::Duration::from_millis(elapsed),
                    Some(16 - elapsed as u32),
                    &mut armed
                ),
                None
            );
        }
        assert_eq!(armed, Some(start + std::time::Duration::from_millis(16)));
        assert_eq!(arm_deadline(start, Some(5), &mut armed), Some(5));
    }

    #[test]
    fn dirty_page_does_not_skip_other_visible_page_ticks() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        let first = page_state("first");
        let second = page_state("second");
        app.interactive_pages = vec![first.clone(), second.clone()];
        assert!(app.interactive_tick());
        assert_eq!(first.dom().text_content(), "first");
        assert_eq!(second.dom().text_content(), "second");
        assert!(!app.interactive_tick());
    }

    #[test]
    fn animation_does_not_enter_static_or_future_page_vms() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        let boot = |source: &str| {
            let state = interactive::State::from_source(Path::new("scheduling.html"), source);
            state.paint(
                &mut crate::ui::draw::DrawList::new(),
                Rect::new(0.0, 0.0, 600.0, 400.0),
                None,
                &crate::ui::theme::configured_palette(false),
            );
            state
        };
        let animated = boot("<script>requestAnimationFrame(function frame() { requestAnimationFrame(frame); });</script>");
        let static_page = boot("<p>static</p>");
        let future_page = boot("<script>setTimeout(() => {}, 60000);</script>");
        app.interactive_pages = vec![animated.clone(), static_page.clone(), future_page.clone()];
        assert!(animated.next_delay().is_some());
        assert_eq!(static_page.next_delay(), None);
        assert!(future_page.next_delay().is_some());
        let static_before = static_page.script_vm_calls();
        let future_before = future_page.script_vm_calls();
        let animated_before = animated.script_vm_calls().0;
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(18));
            assert!(!app.interactive_tick());
            for page in &app.interactive_pages {
                page.next_delay();
            }
        }
        assert_eq!(static_page.script_vm_calls(), static_before);
        assert_eq!(future_page.script_vm_calls(), future_before);
        assert_eq!(animated.script_vm_calls().0, animated_before + 3);
    }

    #[test]
    fn hidden_page_stops_and_resumes_scheduling() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        let state = page_state("resumed");
        app.shell.open_special(
            TabKind::Viewer {
                path: PathBuf::from("timer.html"),
                content: viewer::Content::Interactive(state.clone()),
            },
            "timer",
        );
        app.state.view = WorkspaceView::Editor;
        app.on_interactive_visibility_change(true);
        assert!(app.interactive_timer_request().is_some());
        app.on_interactive_visibility_change(false);
        assert!(app.interactive_pages.is_empty());
        assert!(app.interactive_due.is_none());
        assert_eq!(app.interactive_timer_request(), None);
        assert!(!app.on_timer(HWND::default(), platform::TIMER_INTERACTIVE));
        assert_eq!(state.dom().text_content(), "before");
        app.on_interactive_visibility_change(true);
        assert!(app.interactive_timer_request().is_some());
        assert!(app.interactive_tick());
        assert_eq!(state.dom().text_content(), "resumed");
    }
}

impl App {
    fn interactive_state(&self) -> Option<interactive::State> {
        match self.viewer_tab() {
            Some((_, viewer::Content::Interactive(state))) => Some(state.clone()),
            _ => None,
        }
    }

    pub(super) fn interactive_press(&mut self, hit: interactive::Hit, x: f32, y: f32) {
        let Some(state) = self.interactive_state() else {
            return;
        };
        if hit == interactive::Hit::OpenExternal {
            platform::open_external(&state.path().to_string_lossy());
            return;
        }
        // 窗口过程在每条输入与计时器消息后都会重绘；这里不清空文档排版缓存。
        if state.press(hit, x, y) && matches!(hit, interactive::Hit::Element(..)) {
            // 松开时需要派发 `mouseup` / `change`，并清除按下态。
            self.drag = Some(Drag {
                target: DragTarget::ViewerPan,
                grab_offset: 0.0,
            });
        }
    }

    pub(super) fn interactive_drag(&mut self, x: f32, y: f32) -> bool {
        if self.doc.embeds.has_pressed() {
            return self.doc.embeds.drag_to(x, y);
        }
        if self.ai.panel.embeds.has_pressed() {
            return self.ai.panel.embeds.drag_to(x, y);
        }
        self.interactive_state()
            .is_some_and(|state| state.has_capture() && state.drag_to(x, y))
    }

    pub(super) fn interactive_release(&mut self, at: Option<(f32, f32)>) -> bool {
        if self.doc.embeds.release(at) {
            return true;
        }
        if self.ai.panel.embeds.release(at) {
            return true;
        }
        self.interactive_state()
            .is_some_and(|state| state.release(at))
    }

    pub(super) fn interactive_hover(&mut self, x: f32, y: f32) -> bool {
        if self.drag.is_some() {
            return false;
        }
        let embedded = self.doc.embeds.hover(x, y);
        self.interactive_state()
            .is_some_and(|state| state.hover(x, y))
            | embedded
    }

    /// 页面监听 `keydown` 时由页面使用按键；带 Ctrl 的组合键始终留给应用。
    pub(super) fn interactive_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if ctrl || self.focus != Focus::Main {
            return false;
        }
        if self.content() == MainContent::Document && self.doc.embeds.key_down(key, shift) {
            return true;
        }
        if self.ai.panel.embeds.key_down(key, shift) {
            return true;
        }
        self.interactive_state()
            .is_some_and(|state| state.key_down(key, shift))
    }

    pub(super) fn interactive_timer_request(&mut self) -> Option<u32> {
        let visible = self.interactive_window_is_visible();
        self.sync_interactive_pages(visible);
        if !visible {
            self.interactive_due = None;
            for pool in self.ai_embed_pools().chain(self.document_embed_pools()) {
                pool.hide();
            }
            return None;
        }
        let embeds = self
            .ai_embed_pools()
            .chain(self.document_embed_pools())
            .filter_map(|pool| pool.next_delay())
            .min();
        let page = self
            .interactive_pages
            .iter()
            .filter_map(interactive::State::next_delay)
            .min();
        let delay = match (embeds, page) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        arm_deadline(std::time::Instant::now(), delay, &mut self.interactive_due)
    }

    /// 两个 AI 界面（独立页与侧栏）各自持有一组演示。
    fn ai_embed_pools(&self) -> impl Iterator<Item = &crate::ui::ai_embeds::Pool> {
        std::iter::once(&self.ai.panel.embeds).chain(
            self.ai_surfaces
                .inactive
                .as_deref()
                .map(|inactive| &inactive.panel.embeds),
        )
    }

    /// 一帧结束：更新演示的可见性，释放长时间不可见的运行时。
    pub(super) fn end_ai_embed_frame(&self) {
        for pool in self.ai_embed_pools().chain(self.document_embed_pools()) {
            pool.end_frame();
        }
    }

    fn document_embed_pools(&self) -> impl Iterator<Item = &crate::ui::ai_embeds::Pool> {
        std::iter::once(&self.doc.embeds)
            .chain(self.split.panes.values().map(|pane| &pane.doc.embeds))
    }

    fn visible_interactive_pages(&self) -> Vec<interactive::State> {
        if !matches!(
            self.state.view,
            WorkspaceView::Editor | WorkspaceView::QuickNote
        ) && !self.workspace_panes_visible()
        {
            return Vec::new();
        }
        let mut pages = Vec::new();
        if let Some(state) = self.interactive_state() {
            pages.push(state);
        }
        if self.workspace_panes_visible() {
            for pane in self.split.layout.panes() {
                let state = pane
                    .active_tab()
                    .and_then(|id| self.shell.tab_index_by_id(id))
                    .and_then(|index| match &self.shell.tabs()[index].kind {
                        TabKind::Viewer {
                            content: viewer::Content::Interactive(state),
                            ..
                        } => Some(state.clone()),
                        _ => None,
                    });
                if let Some(state) = state.filter(|state| !pages.contains(state)) {
                    pages.push(state);
                }
            }
        }
        pages
    }

    fn sync_interactive_pages(&mut self, visible: bool) {
        let pages = if visible {
            self.visible_interactive_pages()
        } else {
            Vec::new()
        };
        for previous in &self.interactive_pages {
            if !pages.contains(previous) {
                previous.run_gc();
            }
        }
        self.interactive_pages = pages;
    }

    pub fn on_interactive_visibility_change(&mut self, visible: bool) {
        self.interactive_window_visible = Some(visible);
        self.sync_interactive_pages(visible);
        if !visible {
            self.interactive_due = None;
            for pool in self.ai_embed_pools().chain(self.document_embed_pools()) {
                pool.hide();
            }
        }
    }

    pub(super) fn interactive_window_is_visible(&self) -> bool {
        self.interactive_window_visible
            .unwrap_or_else(|| super::timers::window_visible(HWND(self.hwnd_raw as *mut _)))
    }

    pub(super) fn interactive_reclaim_delay(&mut self) -> Option<u32> {
        let delay = self
            .ai_embed_pools()
            .chain(self.document_embed_pools())
            .filter_map(|pool| pool.reclaim_delay())
            .min();
        arm_deadline(
            std::time::Instant::now(),
            delay,
            &mut self.interactive_reclaim_due,
        )
    }

    pub(super) fn interactive_reclaim(&self) {
        for pool in self.ai_embed_pools().chain(self.document_embed_pools()) {
            pool.reclaim();
        }
    }

    pub(super) fn interactive_tick(&mut self) -> bool {
        let mut changed = false;
        for pool in self.ai_embed_pools().chain(self.document_embed_pools()) {
            changed |= pool.tick();
        }
        for state in &self.interactive_pages {
            changed |= state.tick();
        }
        changed
    }

    /// 截图验收：打开内置 DFS 演示并前进几步，覆盖画布、徽标、列表与控件。
    pub(super) fn prepare_interactive_snapshot(&mut self, folder: &Path) -> anyhow::Result<()> {
        let path = folder.join("深度优先搜索.html");
        std::fs::write(
            &path,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/ui/interactive/fixtures/dfs.html"
            )),
        )?;
        if !self.shell.open_file(&path) {
            anyhow::bail!("interactive page did not open in a tab");
        }
        self.paint(HWND::default())
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let state = self
            .interactive_state()
            .ok_or_else(|| anyhow::anyhow!("interactive content missing"))?;
        let step = state
            .element_by_id("step")
            .ok_or_else(|| anyhow::anyhow!("step button missing"))?;
        for _ in 0..6 {
            let (entries, _, _) = state.layout_entries(self.editor_area);
            let Some((rect, hit)) = entries
                .into_iter()
                .find(|(_, h)| *h == interactive::Hit::Element(step, interactive::Control::Button))
            else {
                anyhow::bail!("step button has no hit area");
            };
            let (x, y) = (
                (rect.left + rect.right) / 2.0,
                (rect.top + rect.bottom) / 2.0,
            );
            state.press(hit, x, y);
            state.release(Some((x, y)));
        }
        if let Some(error) = state.errors().first() {
            anyhow::bail!("interactive page error: {error}");
        }
        self.paint(HWND::default())
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Ok(())
    }
}
