//! 维护窗口过渡和悬停动画的状态与进度。
use super::*;
use std::time::Instant;

const ENTER_MS: f32 = 160.0;
const HOVER_MS: f32 = 110.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum HoverTarget {
    Navigation(Rect),
    Other(Rect),
}

impl HoverTarget {
    pub fn rect(self) -> Rect {
        match self {
            Self::Navigation(rect) | Self::Other(rect) => rect,
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    active: [bool; 8],
    starts: [Option<Instant>; 8],
    pub keyboard: bool,
    pub pointer_pos: Option<(f32, f32)>,
    hover: Option<HoverTarget>,
    pressed: Option<HoverTarget>,
    fades: Vec<(HoverTarget, f32, f32, Instant)>,
}

impl State {
    pub fn sync(&mut self, active: [bool; 8], animate: bool) {
        if active != self.active {
            self.hover = None;
            self.pressed = None;
            self.fades.clear();
        }
        for (i, shown) in active.into_iter().enumerate() {
            if !shown || !animate {
                self.starts[i] = None;
            } else if !self.active[i] {
                self.starts[i] = Some(Instant::now());
            }
            self.active[i] = shown;
        }
        self.fades.retain(|(_, _, to, start)| {
            *to > 0.0 || start.elapsed().as_secs_f32() * 1000.0 < HOVER_MS
        });
    }
    pub fn opacity(&self, index: usize) -> f32 {
        self.starts[index]
            .map(|start| ease(start.elapsed().as_secs_f32() * 1000.0 / ENTER_MS))
            .unwrap_or(1.0)
    }
    pub fn animating(&self) -> bool {
        (0..8).any(|i| self.opacity(i) < 1.0)
            || self.fades.iter().any(|(_, from, to, start)| {
                from != to && start.elapsed().as_secs_f32() * 1000.0 < HOVER_MS
            })
    }
    pub fn pointer(&mut self, rect: Option<Rect>) -> bool {
        self.pointer_target(rect.map(HoverTarget::Other))
    }
    pub fn pointer_target(&mut self, target: Option<HoverTarget>) -> bool {
        if self.hover == target {
            return false;
        }
        self.hover = target;
        let now = Instant::now();
        for (current, from, to, start) in &mut self.fades {
            *from += (*to - *from) * ease(start.elapsed().as_secs_f32() * 1000.0 / HOVER_MS);
            *to = if Some(*current) == target { 1.0 } else { 0.0 };
            *start = now;
        }
        if let Some(target) = target.filter(|target| !self.fades.iter().any(|(v, ..)| v == target))
        {
            self.fades.push((target, 0.0, 1.0, now));
        }
        true
    }
    pub fn paint_hover(&self, list: &mut DrawList, p: &Palette, navigation_area: Rect) {
        for (target, from, to, start) in &self.fades {
            let strength =
                from + (to - from) * ease(start.elapsed().as_secs_f32() * 1000.0 / HOVER_MS);
            if matches!(target, HoverTarget::Navigation(_)) {
                list.push_clip(navigation_area);
            }
            list.rounded_rect_alpha(
                target.rect(),
                0.0,
                if theme::is_dark(p) {
                    p.foreground
                } else {
                    p.accent
                },
                strength * 0.09,
            );
            if matches!(target, HoverTarget::Navigation(_)) {
                list.pop_clip();
            }
        }
        if let Some(target) = self.pressed.filter(|target| {
            self.pointer_pos
                .is_some_and(|(x, y)| target.rect().contains(x, y))
        }) {
            if matches!(target, HoverTarget::Navigation(_)) {
                list.push_clip(navigation_area);
            }
            list.rounded_rect_alpha(target.rect(), 0.0, p.foreground, 0.10);
            if matches!(target, HoverTarget::Navigation(_)) {
                list.pop_clip();
            }
        }
    }

    #[cfg(test)]
    pub fn press(&mut self, rect: Option<Rect>) {
        self.press_target(rect.map(HoverTarget::Other));
    }

    pub fn press_target(&mut self, target: Option<HoverTarget>) {
        self.pressed = target;
    }

    pub fn release(&mut self) -> bool {
        self.pressed.take().is_some()
    }
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn window_motion_finishes_without_idle_timer_and_does_not_restart_on_repaint() {
        let mut motion = State::default();
        let open = [true, false, false, false, false, false, false, false];
        motion.sync(open, true);
        assert!(motion.opacity(0) < 1.0);
        let started = motion.starts[0];
        motion.sync(open, true);
        assert_eq!(motion.starts[0], started);
        motion.starts[0] = Some(Instant::now() - Duration::from_millis(200));
        assert_eq!(motion.opacity(0), 1.0);
        assert!(!motion.animating());
        motion.sync([false; 8], true);
        motion.sync(open, false);
        assert_eq!(motion.opacity(0), 1.0);
        assert!(!motion.animating());
        motion.pointer(Some(Rect::from_size(10., 10., 40., 30.)));
        motion.sync([false; 8], true);
        assert!(motion.hover.is_none() && motion.fades.is_empty());
    }

    #[test]
    fn navigation_feedback_is_clipped_to_the_current_width_during_collapse() {
        use crate::ui::draw::DrawCmd;
        let mut motion = State::default();
        let collapsed = Rect::new(0.0, 32.0, 60.0, 800.0);
        let old_row = Rect::new(8.0, 250.0, 212.0, 286.0);
        motion.pointer_target(Some(HoverTarget::Navigation(old_row)));
        motion.fades[0].3 = Instant::now() - Duration::from_millis(150);
        assert!(motion.pointer_target(Some(HoverTarget::Other(old_row))));
        assert_eq!(
            motion.fades.len(),
            2,
            "identical rectangles retain their feedback origins"
        );
        motion.fades[0].1 = 1.0;
        motion.fades[0].2 = 1.0;
        motion.fades[1].3 = Instant::now() - Duration::from_millis(150);
        motion.press_target(Some(HoverTarget::Navigation(old_row)));
        motion.pointer_pos = Some((70.0, 260.0));
        let mut list = DrawList::new();
        motion.paint_hover(&mut list, theme::tokens().palette(false), collapsed);
        let mut clip = None;
        let mut clipped_feedback = 0;
        let mut other_feedback = 0;
        for command in list.cmds() {
            match command {
                DrawCmd::PushClip { rect } => clip = Some(*rect),
                DrawCmd::PopClip => clip = None,
                DrawCmd::RoundedRectAlpha { rect, .. } if *rect == old_row => {
                    if let Some(clip) = clip {
                        assert_eq!(clip, collapsed);
                        clipped_feedback += 1;
                    } else {
                        other_feedback += 1;
                    }
                }
                _ => {}
            }
        }
        assert_eq!(
            clipped_feedback, 2,
            "navigation hover and press stay inside the rail"
        );
        assert_eq!(
            other_feedback, 1,
            "overlapping non-navigation feedback keeps its own area"
        );
        assert!(list.finish().is_ok());
    }

    #[test]
    fn window_motion_d2d_layers_render_real_settings_without_changing_hit_regions() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            let snapshot = app.renderer.prepare_snapshot(1200, 800, 96.).unwrap();
            app.open_settings("notifications");
            let palette = theme::configured_palette(false);
            let viewport = app.renderer.viewport();
            let mut reference = None;
            for opacity in [0.25, 0.7, 1.0] {
                app.list.clear();
                app.list.rect(viewport, 0x64748b);
                let start = app.list.cmds().len();
                app.paint_settings_overlay(&palette);
                let rect = app.prefs.nav_layout.entries[0].0;
                if let Some(previous) = reference {
                    assert_eq!(rect, previous);
                }
                reference = Some(rect);
                app.list.fade_since(start, viewport, opacity);
                assert!(app.list.finish().is_ok());
                app.renderer
                    .present(HWND::default(), palette.background, &app.list)
                    .unwrap();
                if let Some(output) = std::env::var_os("MOCHI_WINDOW_MOTION_QA") {
                    let output = PathBuf::from(output);
                    std::fs::create_dir_all(&output).unwrap();
                    app.renderer
                        .save_snapshot(&snapshot, &output.join(format!("settings-{opacity}.png")))
                        .unwrap();
                }
            }
            let rect = app.prefs.nav_layout.entries[1].0;
            assert!(app.on_mouse_move(rect.left + 8., rect.top + 8.));
            assert_eq!(app.window_motion.hover, Some(HoverTarget::Other(rect)));
            // Hold the real hover transition at its first frame while querying native
            // timers. A paused test thread can otherwise outlive the entire 110 ms fade.
            let (_, from, to, start) = app
                .window_motion
                .fades
                .iter_mut()
                .find(|(target, ..)| *target == HoverTarget::Other(rect))
                .unwrap();
            assert!(*from < *to);
            *start = Instant::now() + std::time::Duration::from_secs(60);
            assert!(app
                .take_timer_requests()
                .iter()
                .any(|(id, _)| *id == platform::TIMER_WINDOW_MOTION));
            app.close_settings();
            app.paint(HWND::default()).unwrap();
            assert_ne!(app.window_motion.hover, Some(HoverTarget::Other(rect)));
        }
    }
}

impl App {
    pub(super) fn window_hover_rect(&self, x: f32, y: f32) -> Option<Rect> {
        self.window_hover_target(x, y).map(HoverTarget::rect)
    }

    pub(super) fn window_hover_target(&self, x: f32, y: f32) -> Option<HoverTarget> {
        let viewport = self.renderer.viewport();
        match self.top_overlay_layer() {
            Some(overlays::Layer::Notifications) => {
                return self
                    .notification_layout()
                    .controls
                    .into_iter()
                    .find(|(rect, _)| rect.contains(x, y))
                    .map(|(rect, _)| HoverTarget::Other(rect));
            }
            Some(overlays::Layer::Dialog) => {
                let dialog = self.overlays.dialog.as_ref().unwrap();
                let (_, _, _, buttons, close) = dialog.parts(viewport);
                return std::iter::once(close)
                    .chain(buttons)
                    .find(|rect| rect.contains(x, y))
                    .map(HoverTarget::Other);
            }
            Some(overlays::Layer::Settings) | None => {}
            Some(overlays::Layer::Wiki) => {
                if self
                    .wiki_suggestions
                    .suggestion
                    .as_ref()
                    .unwrap()
                    .menu
                    .rect
                    .contains(x, y)
                {
                    return None;
                }
            }
            Some(_) => return None,
        }
        let Some((tab, section)) = self.overlays.settings_overlay.as_ref() else {
            if self.automation.panel.is_some() || self.base_detail_open() {
                return None;
            }
            if self.state.view == WorkspaceView::MochiAi {
                let layout = &self.ai_page_controller().layout;
                if let Some(hit @ assistant::Hit::NavigateMessage(_)) = layout.hit(x, y) {
                    return layout
                        .rect_of(hit)
                        .and_then(|rect| {
                            let nav = layout.navigation_rect?;
                            Some(rect.intersect(&Rect::new(
                                nav.left,
                                nav.top + 8.0,
                                nav.right,
                                nav.bottom,
                            )))
                        })
                        .map(HoverTarget::Other);
                }
            }
            if self.content() == MainContent::Document {
                if let Some(rect) = outline::hover_rect(
                    self.outline.viewport.area,
                    self.active_outline_count(),
                    self.outline.viewport.scroll,
                    x,
                    y,
                ) {
                    return Some(HoverTarget::Other(rect));
                }
            }
            let hit = self.nav_layout.hit(x, y)?;
            return matches!(
                hit,
                NavHit::Settings
                    | NavHit::Search
                    | NavHit::Collapse
                    | NavHit::Item(_)
                    | NavHit::Library(_)
                    | NavHit::TypeHeader(_)
                    | NavHit::TypeAdd(_)
                    | NavHit::TypeIcon(_)
                    | NavHit::PluginEntry(_)
            )
            .then(|| self.nav_layout.rect_of(hit))
            .flatten()
            .map(HoverTarget::Navigation);
        };
        let modal = self.settings_overlay_rect();
        if !modal.contains(x, y) {
            return None;
        }
        let close = settings::close_rect(modal);
        if close.contains(x, y) {
            return Some(HoverTarget::Other(close));
        }
        if let Some((r, _)) = self
            .prefs
            .nav_layout
            .entries
            .iter()
            .find(|(r, _)| r.contains(x, y))
        {
            return Some(HoverTarget::Other(*r));
        }
        if Self::is_provider_settings(tab, section) {
            return None;
        }
        if tab == "plugins" {
            return self
                .plugins
                .manage
                .settings
                .buttons
                .iter()
                .find(|(r, _)| r.contains(x, y))
                .map(|(r, _)| HoverTarget::Other(*r));
        }
        let lay = &self.prefs.content_layout;
        if !self.prefs.search.text().is_empty() && lay.search_clear_rect.contains(x, y) {
            return Some(HoverTarget::Other(lay.search_clear_rect));
        }
        if lay.search_rect.contains(x, y) {
            return Some(HoverTarget::Other(lay.search_rect));
        }
        if lay.update_check_rect.contains(x, y) {
            return Some(HoverTarget::Other(lay.update_check_rect));
        }
        if lay.shell_menu_rect.contains(x, y) && lay.body.contains(x, y) {
            return Some(HoverTarget::Other(lay.shell_menu_rect));
        }
        if lay.default_apps_rect.contains(x, y) && lay.body.contains(x, y) {
            return Some(HoverTarget::Other(lay.default_apps_rect));
        }
        if lay.clipper_ext_folder_rect.contains(x, y) && lay.body.contains(x, y) {
            return Some(HoverTarget::Other(lay.clipper_ext_folder_rect));
        }
        if let Some(i) = lay.reset_hit(x, y) {
            if app_settings::descriptors()
                .get(i)
                .is_some_and(|d| self.app_settings.read(d) != d.default_value)
            {
                return lay
                    .control_rect(i)
                    .map(|c| HoverTarget::Other(settings::reset_rect(c)));
            }
        }
        if let Some(i) = lay.hit(x, y) {
            return lay.control_rect(i).map(HoverTarget::Other);
        }
        if lay.body.contains(x, y) {
            if let Some((r, _)) = lay
                .navigation
                .entries
                .iter()
                .find(|(r, _)| r.contains(x, y))
            {
                return Some(HoverTarget::Other(*r));
            }
            if let Some((r, _)) = lay
                .context_menus
                .entries
                .iter()
                .find(|(r, _)| r.contains(x, y))
            {
                return Some(HoverTarget::Other(*r));
            }
            if let Some((r, _)) = lay.shortcuts.iter().find(|(r, _)| r.contains(x, y)) {
                return Some(HoverTarget::Other(*r));
            }
        }
        lay.background_buttons
            .iter()
            .find(|(r, _)| r.contains(x, y) && lay.body.contains(x, y))
            .map(|(r, _)| HoverTarget::Other(*r))
    }
}
