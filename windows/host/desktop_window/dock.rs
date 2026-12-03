//! 边缘抽屉始终显示在其他应用上方；关闭时只露出窄窄的把手。
use super::*;
use std::time::{Duration, Instant};
use windows::Win32::UI::Shell::{
    QUERY_USER_NOTIFICATION_STATE, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
pub(super) const TIMER_ID: usize = 0x4d44_4f43;
pub(super) const EDGE_HOVER_DELAY_MS: u64 = 260;

pub(super) fn notification_state_blocks_topmost(state: QUERY_USER_NOTIFICATION_STATE) -> bool {
    matches!(state, QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
}

pub(super) fn fullscreen_do_not_disturb() -> bool {
    #[cfg(test)]
    {
        false
    }
    #[cfg(not(test))]
    // SAFETY: 无参数查询系统当前全屏或演示通知状态。
    unsafe {
        windows::Win32::UI::Shell::SHQueryUserNotificationState()
            .is_ok_and(notification_state_blocks_topmost)
    }
}

/// 判断鼠标是否命中贴边抽屉的「露出把手胶囊热区」：
/// 1. 鼠标按键按下拖拽期间（如拉浏览器滚动条、拖拽窗口）不触发边缘滑出；
/// 2. 避开屏幕与工作区四角 `48px`（系统右上角关闭按钮、右下角显示桌面热角）；
/// 3. 沿边缘方向严格限制在露出的把手胶囊高度/宽度范围（含 ±8 DIP 容差），避免用整张卡片全高拦截滚动条。
#[allow(clippy::too_many_arguments)]
pub(super) fn should_trigger_edge_open(
    cursor: POINT,
    edge: Edge,
    open_x: i32,
    open_y: i32,
    width: i32,
    height: i32,
    work: RECT,
    monitor: RECT,
    scale: f32,
    mouse_button_down: bool,
) -> bool {
    if mouse_button_down {
        return false;
    }
    let corner_guard = (48.0 * scale).round().max(32.0) as i32;
    for bounds in [monitor, work] {
        let near_h_edge = (cursor.x - bounds.left).abs() < corner_guard
            || (bounds.right - cursor.x).abs() < corner_guard;
        let near_v_edge = (cursor.y - bounds.top).abs() < corner_guard
            || (bounds.bottom - cursor.y).abs() < corner_guard;
        if near_h_edge && near_v_edge {
            return false;
        }
    }
    let trigger = (7.0 * scale).round().max(5.0) as i32;
    let pad = (8.0 * scale).round() as i32;
    match edge {
        Edge::Left | Edge::Right => {
            let h_dip = height as f32 / scale.max(0.5);
            let pill_px = ((h_dip * 0.36).clamp(28.0_f32.min(h_dip), 76.0) * scale).round() as i32;
            let half = (pill_px / 2 + pad).min((height / 2).max(1));
            let center_y = open_y + height / 2;
            let in_capsule = cursor.y >= center_y - half && cursor.y <= center_y + half;
            let in_edge = match edge {
                Edge::Left => cursor.x >= work.left && cursor.x <= work.left + trigger,
                Edge::Right => cursor.x <= work.right && cursor.x >= work.right - trigger,
                _ => false,
            };
            in_edge && in_capsule
        }
        Edge::Top | Edge::Bottom => {
            let w_dip = width as f32 / scale.max(0.5);
            let pill_px = ((w_dip * 0.36).clamp(28.0_f32.min(w_dip), 76.0) * scale).round() as i32;
            let half = (pill_px / 2 + pad).min((width / 2).max(1));
            let center_x = open_x + width / 2;
            let in_capsule = cursor.x >= center_x - half && cursor.x <= center_x + half;
            let in_edge = match edge {
                Edge::Top => cursor.y >= work.top && cursor.y <= work.top + trigger,
                Edge::Bottom => cursor.y <= work.bottom && cursor.y >= work.bottom - trigger,
                _ => false,
            };
            in_edge && in_capsule
        }
    }
}
#[derive(Default)]
pub(super) struct DockState {
    pub progress: f32,
    pub suspended: bool,
    pub last: Option<Instant>,
    pub timer_period: u32,
    pub reveal_until: Option<Instant>,
    open: bool,
    pending: Option<(bool, Instant)>,
    pending_deadline: Option<Instant>,
}

impl DockState {
    /// 只保留最新目标；重复轮询不会延后截止时间，也不会累积动画。
    fn request(&mut self, open: bool, now: Instant, delay: Duration) -> bool {
        if open == self.open {
            self.pending = None;
            self.pending_deadline = None;
            return false;
        }
        let since = match self.pending {
            Some((target, since)) if target == open => since,
            _ => {
                self.pending = Some((open, now));
                now
            }
        };
        if now.duration_since(since) < delay {
            self.pending_deadline = Some(since + delay);
            return false;
        }
        self.open = open;
        self.pending = None;
        self.pending_deadline = None;
        self.last = Some(now);
        true
    }

    pub(super) fn hold_open(&mut self) {
        self.open = true;
        self.pending = None;
        self.pending_deadline = None;
        self.last = None;
    }

    pub(super) fn reveal_for(&mut self, duration: Duration) {
        self.open = true;
        self.progress = 1.0;
        self.pending = None;
        self.pending_deadline = None;
        self.last = None;
        self.reveal_until = Some(Instant::now() + duration);
    }

    fn advance(&mut self, now: Instant, speed: u8) {
        let elapsed = self
            .last
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.08));
        self.last = Some(now);
        self.progress = (self.progress
            + if self.open {
                elapsed / 0.20
            } else {
                -elapsed / [0.001, 0.16, 0.36, 0.70][speed.min(3) as usize]
            })
        .clamp(0.0, 1.0);
        if self.progress == if self.open { 1.0 } else { 0.0 } {
            self.last = None;
        }
    }

    fn polling_period(&self) -> u32 {
        let in_transition = self.progress > 0.0 && self.progress < 1.0;
        let pending_edge =
            (self.open && self.progress < 1.0) || (!self.open && self.progress > 0.0);
        if in_transition || pending_edge {
            16
        } else {
            [self.pending_deadline, self.reveal_until]
                .into_iter()
                .flatten()
                .map(|deadline| {
                    deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis()
                        .clamp(USER_TIMER_MINIMUM as u128, u32::MAX as u128)
                        as u32
                })
                .min()
                .unwrap_or(0)
        }
    }
}

/// # Safety
/// `hwnd` 必须属于当前 UI 线程的有效卡片窗口。
unsafe fn polling(hwnd: HWND, dock: &mut DockState, period: u32) {
    if dock.timer_period == period {
        return;
    }
    // SAFETY: 仅通过消息队列定时器 `TIMER_ID` 更新轮询周期，不使用回调指针。
    unsafe {
        if period == 0 {
            let _ = KillTimer(Some(hwnd), TIMER_ID);
            dock.timer_period = 0;
        } else if SetTimer(Some(hwnd), TIMER_ID, period, None) != 0 {
            dock.timer_period = period;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

pub(crate) fn resolve_edge(x: i32, y: i32, width: i32, height: i32, work: RECT) -> Edge {
    let distances = [
        ((x - work.left).abs(), Edge::Left),
        ((work.right - x - width).abs(), Edge::Right),
        ((y - work.top).abs(), Edge::Top),
        ((work.bottom - y - height).abs(), Edge::Bottom),
    ];
    distances
        .into_iter()
        .min_by_key(|(distance, _)| *distance)
        .unwrap()
        .1
}

pub(super) fn retracted_edge(s: &State, hwnd: HWND) -> Option<Edge> {
    if s.spec.embedded
        || !s.spec.appearance.edge_dock
        || s.dock.suspended
        || s.dock.progress >= 0.88
    {
        return None;
    }
    // SAFETY: `MONITORINFO::cbSize` 已按类型大小初始化，只读查询所在显示器工作区。
    unsafe {
        let monitor = MonitorFromPoint(
            POINT {
                x: s.spec.x,
                y: s.spec.y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let width = (s.spec.width as f32 * scale) as i32;
        let height = (s.spec.height as f32 * scale) as i32;
        Some(resolve_edge(s.spec.x, s.spec.y, width, height, info.rcWork))
    }
}

pub(super) fn edge_position(
    spec: &Spec,
    work: RECT,
    scale: f32,
    progress: f32,
) -> (i32, i32, Edge) {
    let width = (spec.width as f32 * scale) as i32;
    let height = (if spec.appearance.capsule {
        44.0
    } else {
        spec.height as f32
    } * scale) as i32;
    let edge = resolve_edge(spec.x, spec.y, width, height, work);
    let mut x = spec.x.clamp(work.left, (work.right - width).max(work.left));
    let mut y = spec.y.clamp(work.top, (work.bottom - height).max(work.top));
    let t = progress.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let handle = (8.0 * scale).round() as i32;
    match edge {
        Edge::Left => x = work.left - width + handle + ((width - handle) as f32 * ease) as i32,
        Edge::Right => x = work.right - handle - ((width - handle) as f32 * ease) as i32,
        Edge::Top => y = work.top - height + handle + ((height - handle) as f32 * ease) as i32,
        Edge::Bottom => y = work.bottom - handle - ((height - handle) as f32 * ease) as i32,
    }
    (x, y, edge)
}
pub(super) fn configure(hwnd: HWND) {
    // SAFETY: UI 线程分段借用 `state(hwnd)`，在调用 `SetWindowPos` 与 `sync_mouse_passthrough` 时不跨越同步消息保持悬垂借用。
    unsafe {
        let floating = {
            let Some(s) = state(hwnd) else { return };
            if s.context_active {
                return;
            }
            s.spec.appearance.edge_dock || s.spec.appearance.pinned
        };
        let host_topmost = super::shell_layer::is_topmost(super::shell_layer::desktop_host().0);
        let target_topmost = floating || host_topmost;
        if super::shell_layer::is_topmost(hwnd) != target_topmost {
            if let Some(s) = state(hwnd) {
                s.allow_z = true;
            }
            let _ = SetWindowPos(
                hwnd,
                Some(if target_topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOREDRAW,
            );
            if let Some(s) = state(hwnd) {
                s.allow_z = false;
            }
        }
        let Some(s) = state(hwnd) else { return };
        if s.spec.appearance.edge_dock && !s.dock.suspended {
            let period = s.dock.polling_period();
            polling(hwnd, &mut s.dock, period);
        } else {
            polling(hwnd, &mut s.dock, 0);
            if !s.spec.appearance.edge_dock {
                s.dock = DockState::default();
            }
        }
        super::sync_mouse_passthrough(hwnd);
    }
    refresh_visibility(hwnd);
    tick(hwnd);
}
fn next_fullscreen_visibility(
    context_active: bool,
    manages_topmost: bool,
    hidden_for_fullscreen: &mut bool,
    dnd: bool,
) -> Option<bool> {
    if context_active {
        return None;
    }
    if !manages_topmost {
        if *hidden_for_fullscreen {
            *hidden_for_fullscreen = false;
            return Some(false);
        }
        return None;
    }
    if *hidden_for_fullscreen == dnd {
        return None;
    }
    *hidden_for_fullscreen = dnd;
    Some(dnd)
}

pub(super) fn refresh_visibility(hwnd: HWND) {
    let dnd = fullscreen_do_not_disturb();
    // SAFETY: 在借用外显示或隐藏窗口，避免 ShowWindow 同步激活消息重入。
    let visibility = unsafe {
        state(hwnd).and_then(|s| {
            next_fullscreen_visibility(
                s.context_active,
                s.spec.appearance.edge_dock || s.spec.appearance.pinned,
                &mut s.hidden_for_fullscreen,
                dnd,
            )
        })
    };
    if let Some(hidden) = visibility {
        unsafe {
            #[cfg(not(test))]
            {
                let _ = ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
            #[cfg(test)]
            if hidden {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        live::sync(hwnd);
    }
}
pub(super) fn tick(hwnd: HWND) {
    // SAFETY: 在 UI 线程定时器回调中推进贴边抽屉动画，`MONITORINFO::cbSize` 已正确初始化。
    unsafe {
        let Some(s) = state(hwnd) else {
            return;
        };
        if !s.spec.appearance.edge_dock || s.dock.suspended || s.dragging || s.context_active {
            polling(hwnd, &mut s.dock, 0);
            return;
        }
        if fullscreen_do_not_disturb() {
            s.dock.open = false;
            s.dock.progress = 0.0;
            s.dock.pending = None;
            s.dock.pending_deadline = None;
            s.dock.reveal_until = None;
            if !s.hidden_for_fullscreen {
                s.hidden_for_fullscreen = true;
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            polling(hwnd, &mut s.dock, 0);
            super::sync_mouse_passthrough(hwnd);
            live::sync(hwnd);
            return;
        } else if s.hidden_for_fullscreen {
            s.hidden_for_fullscreen = false;
            #[cfg(not(test))]
            {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        let monitor = MonitorFromPoint(
            POINT {
                x: s.spec.x,
                y: s.spec.y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let prev_progress = s.dock.progress;
        let (open_x, open_y, edge) = edge_position(&s.spec, info.rcWork, scale, 1.0);
        let width = (s.spec.width as f32 * scale) as i32;
        let height = (if s.spec.appearance.capsule {
            44.0
        } else {
            s.spec.height as f32
        } * scale) as i32;
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let mouse_down = super::wake::async_mouse_buttons() != 0;
        let near = should_trigger_edge_open(
            cursor,
            edge,
            open_x,
            open_y,
            width,
            height,
            info.rcWork,
            info.rcMonitor,
            scale,
            mouse_down,
        );
        let mut current = RECT::default();
        if GetWindowRect(hwnd, &mut current).is_err() {
            return;
        }
        // 收回后腾出的区域属于其他应用；不能再用完全展开的矩形触发弹出。
        let within = cursor.x >= current.left
            && cursor.x < current.right
            && cursor.y >= current.top
            && cursor.y < current.bottom;
        let now = Instant::now();
        let revealed = if s.dock.reveal_until.is_some_and(|until| now < until) {
            true
        } else {
            s.dock.reveal_until = None;
            false
        };
        let editing = s
            .composer
            .is_some_and(|edit| windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == edit);
        let forced = editing || revealed;
        let keep = forced || near || (s.dock.open && within);
        let delay = if forced || (keep && s.dock.open) {
            Duration::ZERO
        } else if keep {
            Duration::from_millis(EDGE_HOVER_DELAY_MS)
        } else {
            Duration::from_millis([80, 100, 350, 800][s.spec.appearance.dock_speed.min(3) as usize])
        };
        s.dock.request(keep, now, delay);
        s.dock.advance(now, s.spec.appearance.dock_speed);
        let (x, y, _) = edge_position(&s.spec, info.rcWork, scale, s.dock.progress);
        if current.left != x
            || current.top != y
            || current.right - current.left != width
            || current.bottom - current.top != height
        {
            s.allow_z = true;
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE,
            );
            s.allow_z = false;
        }
        if (prev_progress < 0.88) != (s.dock.progress < 0.88) {
            invalidate(hwnd);
        }
        let period = s.dock.polling_period();
        polling(hwnd, &mut s.dock, period);
        super::sync_mouse_passthrough(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_resume_starts_one_animation_without_consuming_modal_elapsed_time() {
        let now = Instant::now();
        let mut dock = DockState::default();
        dock.last = Some(now - Duration::from_secs(30));
        dock.hold_open();
        assert_eq!(dock.progress, 0.0);
        assert_eq!(dock.polling_period(), 16);
        dock.advance(now, 1);
        assert_eq!(
            dock.progress, 0.0,
            "modal elapsed time must not jump the drawer"
        );
        dock.advance(now + Duration::from_millis(16), 1);
        assert!(dock.progress > 0.0 && dock.progress < 1.0);
    }
    #[test]
    fn stable_drawers_stop_and_only_transitions_or_deadlines_arm_a_timer() {
        let mut dock = DockState::default();
        assert_eq!(dock.polling_period(), 0);
        dock.hold_open();
        dock.progress = 1.0;
        assert_eq!(dock.polling_period(), 0);
        let now = Instant::now();
        dock.request(false, now, Duration::from_millis(350));
        assert!((USER_TIMER_MINIMUM..=350).contains(&dock.polling_period()));
        dock.request(true, now, Duration::ZERO);
        assert_eq!(
            dock.polling_period(),
            0,
            "reentry cancels the sole close deadline"
        );
        dock.request(false, now, Duration::ZERO);
        assert_eq!(dock.polling_period(), 16);
        dock.reveal_for(Duration::from_secs(3));
        assert!((USER_TIMER_MINIMUM..=3000).contains(&dock.polling_period()));
    }
    #[test]
    fn edge_jitter_is_merged_and_one_visit_opens_only_once() {
        let mut dock = DockState::default();
        let start = Instant::now();
        let dwell = Duration::from_millis(80);
        for (ms, near) in [(0, true), (20, false), (30, true), (60, false)] {
            assert!(!dock.request(near, start + Duration::from_millis(ms), dwell));
        }
        assert!(!dock.open);
        assert!(!dock.request(true, start + Duration::from_millis(100), dwell));
        assert!(!dock.request(true, start + Duration::from_millis(150), dwell));
        assert!(dock.request(true, start + Duration::from_millis(180), dwell));
        for ms in (181..=500).step_by(16) {
            assert!(!dock.request(true, start + Duration::from_millis(ms), dwell));
        }
        assert!(dock.open);
        assert!(dock.pending.is_none());
    }

    #[test]
    fn repeated_leave_samples_do_not_stack_close_delays() {
        let mut dock = DockState::default();
        dock.hold_open();
        let start = Instant::now();
        let delay = Duration::from_millis(350);
        for ms in (0..350).step_by(16) {
            assert!(!dock.request(false, start + Duration::from_millis(ms), delay));
        }
        assert!(dock.request(false, start + delay, delay));
        assert!(!dock.request(false, start + delay + delay, delay));
        assert!(!dock.open);
        assert!(dock.pending.is_none());
    }

    #[test]
    fn reentry_cancels_pending_close_and_animation_follows_one_target() {
        let mut dock = DockState::default();
        dock.progress = 1.0;
        dock.hold_open();
        let start = Instant::now();
        let delay = Duration::from_millis(100);
        dock.request(false, start, delay);
        dock.request(true, start + Duration::from_millis(80), delay);
        assert!(dock.open);
        assert!(dock.pending.is_none());
        dock.request(false, start + Duration::from_millis(90), delay);
        assert!(!dock.request(false, start + Duration::from_millis(100), delay));
        assert!(dock.request(false, start + Duration::from_millis(190), delay));
        dock.advance(start + Duration::from_millis(190), 1);
        for ms in (206..=398).step_by(16) {
            let before = dock.progress;
            dock.advance(start + Duration::from_millis(ms), 1);
            assert!(dock.progress <= before);
        }
        assert_eq!(dock.progress, 0.0);
        assert_eq!(dock.polling_period(), 0);
    }

    #[test]
    fn drawer_positions_support_negative_monitors_and_keep_a_handle() {
        let spec = Spec {
            appearance: Default::default(),
            id: "test".into(),
            title: String::new(),
            x: -1920,
            y: 100,
            width: 400,
            height: 400,
            locked: false,
            dark: false,
            embedded: false,
        };
        let work = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(
            edge_position(&spec, work, 1.0, 0.0),
            (-2312, 100, Edge::Left)
        );
        assert_eq!(
            edge_position(&spec, work, 1.0, 1.0),
            (-1920, 100, Edge::Left)
        );
        let halfway = edge_position(&spec, work, 1.0, 0.5).0;
        assert!(halfway > -2312 && halfway < -1920);
    }

    #[test]
    fn edge_trigger_guards_scrollbar_drag_screen_corners_and_non_capsule_span() {
        use windows::Win32::UI::Shell::{QUNS_ACCEPTS_NOTIFICATIONS, QUNS_BUSY};
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        // 右侧贴边卡片：open_y = 0, height = 480（中心在 y = 240，胶囊高 76 + 两侧容差 8 => 194..=286）
        let check = |x: i32, y: i32, mouse_down: bool| {
            should_trigger_edge_open(
                POINT { x, y },
                Edge::Right,
                1440,
                0,
                480,
                480,
                work,
                monitor,
                1.0,
                mouse_down,
            )
        };
        // 1. 正常悬停在把手胶囊中心且未按鼠标：允许触发
        assert!(check(1918, 240, false));
        // 2. 按住鼠标左键拖拽滚动条滑块滑过胶囊中心：不触发
        assert!(!check(1918, 240, true));
        // 3. 悬停在胶囊以外的卡片上下段（例如 y = 90 或 y = 420 拉浏览器滚动条）：不触发
        assert!(!check(1918, 90, false));
        assert!(!check(1918, 420, false));
        // 4. 移动鼠标点击右上角最大化窗口关闭按钮（x = 1918, y = 12，位于 48px 热角保护区内）：不触发
        let check_top_corner = should_trigger_edge_open(
            POINT { x: 1918, y: 12 },
            Edge::Right,
            1440,
            0,
            480,
            60,
            work,
            monitor,
            1.0,
            false,
        );
        assert!(!check_top_corner);

        // 5. 全屏 D3D 游戏与 PPT 演示态识别
        assert!(notification_state_blocks_topmost(
            QUNS_RUNNING_D3D_FULL_SCREEN
        ));
        assert!(notification_state_blocks_topmost(QUNS_PRESENTATION_MODE));
        assert!(!notification_state_blocks_topmost(QUNS_BUSY));
        assert!(!notification_state_blocks_topmost(
            QUNS_ACCEPTS_NOTIFICATIONS
        ));
    }

    #[test]
    fn disabling_dock_and_pin_restores_fullscreen_hidden_card() {
        let mut hidden = true;
        assert_eq!(
            next_fullscreen_visibility(false, false, &mut hidden, true),
            Some(false)
        );
        assert!(!hidden);
        assert_eq!(
            next_fullscreen_visibility(false, false, &mut hidden, true),
            None
        );
    }
}

pub(super) fn toggle_suspended(hwnd: HWND) {
    // SAFETY: UI 线程切换抽屉暂停状态并在展开位置重新安放窗口。
    unsafe {
        if let Some(s) = state(hwnd) {
            s.dock.suspended = !s.dock.suspended;
            s.dock.progress = 1.0;
            s.dock.hold_open();
            if s.dock.suspended {
                let mut shown = s.spec.clone();
                let monitor = MonitorFromPoint(
                    POINT {
                        x: shown.x,
                        y: shown.y,
                    },
                    MONITOR_DEFAULTTONEAREST,
                );
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    let (x, y, _) = edge_position(
                        &shown,
                        info.rcWork,
                        GetDpiForWindow(hwnd).max(96) as f32 / 96.0,
                        1.0,
                    );
                    shown.x = x;
                    shown.y = y;
                }
                place(hwnd, &shown);
            }
        }
    }
    configure(hwnd);
    invalidate(hwnd);
}
