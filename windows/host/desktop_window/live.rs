//! 仅为下一次可见变化设置定时器；未聚焦输入框不产生周期唤醒。
use super::*;
use chrono::{
    format::{Fixed, Item, Numeric, StrftimeItems},
    Timelike,
};
use mochi_core::desktop_cards::studio::{Kind, Node};
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;

pub(super) struct Runtime {
    epoch: Instant,
    focused: bool,
    blink: Option<u32>,
    pub caret_visible: bool,
    phase: Option<u8>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            focused: false,
            blink: None,
            caret_visible: false,
            phase: None,
        }
    }
}

impl Runtime {
    fn focus(&mut self, focused: bool, blink: u32, now: Instant, reset: bool) {
        let blink = (blink != 0 && blink != u32::MAX).then_some(blink);
        if reset || self.focused != focused || self.blink != blink {
            self.epoch = now;
            self.caret_visible = focused;
        }
        self.focused = focused;
        self.blink = blink;
    }

    fn caret(&self, now: Instant) -> bool {
        self.focused
            && self.blink.is_none_or(|blink| {
                now.duration_since(self.epoch).as_millis() / blink as u128 % 2 == 0
            })
    }

    fn caret_delay(&self, now: Instant) -> Option<u32> {
        self.blink.filter(|_| self.focused).map(|blink| {
            blink - (now.duration_since(self.epoch).as_millis() % blink as u128) as u32
        })
    }
}

fn clock_format(node: &Node) -> &str {
    if !node.target.is_empty() {
        &node.target
    } else if node.kind == Kind::Date {
        "%Y-%m-%d"
    } else {
        "%H:%M:%S"
    }
}

/// 格式字面量不需要时钟；按显示精度选择秒、分、时或本地午夜。
fn clock_step(node: &Node) -> Option<u32> {
    if node.kind == Kind::AnalogClock {
        return Some(1);
    }
    if !matches!(node.kind, Kind::Clock | Kind::Date) {
        return None;
    }
    let mut step = None;
    for item in StrftimeItems::new(clock_format(node)) {
        let next = match item {
            Item::Error => return None,
            Item::Numeric(n, _) => match n {
                Numeric::Second | Numeric::Timestamp | Numeric::Nanosecond => 1,
                Numeric::Minute => 60,
                Numeric::Hour | Numeric::Hour12 => 3600,
                _ => 86_400,
            },
            Item::Fixed(f) => match f {
                Fixed::RFC2822
                | Fixed::RFC3339
                | Fixed::Nanosecond
                | Fixed::Nanosecond3
                | Fixed::Nanosecond6
                | Fixed::Nanosecond9
                | Fixed::Internal(_) => 1,
                Fixed::LowerAmPm | Fixed::UpperAmPm => 3600,
                _ => 86_400,
            },
            _ => continue,
        };
        step = Some(step.map_or(next, |old: u32| old.min(next)));
    }
    step
}

fn clock_nodes<'a>(spec: &Spec, view: &'a View) -> impl Iterator<Item = &'a Node> {
    let include = !spec.appearance.capsule && widgets::is_studio(view);
    view.studio.nodes.iter().filter(move |n| {
        include && !n.hidden && matches!(n.kind, Kind::Clock | Kind::Date | Kind::AnalogClock)
    })
}

pub(super) fn same_clock_content(spec: &Spec, view: &View, before: i64, after: i64) -> bool {
    clock_nodes(spec, view).all(|node| {
        if node.kind == Kind::AnalogClock {
            before == after
        } else {
            widgets::clock_text(node, before) == widgets::clock_text(node, after)
        }
    })
}

fn clock_delay(spec: &Spec, view: &View, now: chrono::DateTime<chrono::Local>) -> Option<u32> {
    let step = clock_nodes(spec, view).filter_map(clock_step).min()?;
    if step == 86_400 {
        return now
            .date_naive()
            .succ_opt()
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .and_then(|d| d.and_local_timezone(chrono::Local).earliest())
            .map(|next| (next - now).num_milliseconds().clamp(1, u32::MAX as i64) as u32)
            .or(Some(3_600_000));
    }
    let interval = step * 1000;
    Some(
        interval
            - (now.num_seconds_from_midnight() * 1000 + now.timestamp_subsec_millis()) % interval,
    )
}

fn streaming(spec: &Spec, view: &View) -> bool {
    !spec.appearance.capsule && widgets::has_chat(view) && view.live.streaming
}

fn phase() -> u8 {
    ((mochi_core::jstime::now_millis() / 120) % 8) as u8
}

pub(super) fn input_changed(hwnd: HWND) {
    sync_focus(hwnd, true);
    schedule(hwnd);
}

fn sync_focus(hwnd: HWND, reset: bool) -> bool {
    // SAFETY: 查询与更新当前 UI 线程输入控件状态；不发送同步窗口消息。
    unsafe {
        state(hwnd).is_some_and(|s| {
            let focused = s.view.active_input != InputMode::None
                && s.composer.is_some_and(|edit| GetFocus() == edit);
            let before = s.live_runtime.caret_visible;
            s.live_runtime
                .focus(focused, GetCaretBlinkTime(), Instant::now(), reset);
            before != s.live_runtime.caret_visible
        })
    }
}

pub(super) fn sync(hwnd: HWND) {
    if sync_focus(hwnd, false) {
        invalidate(hwnd);
    }
    schedule(hwnd);
}

fn schedule(hwnd: HWND) {
    // SAFETY: 唯一窗口定时器采用消息方式，状态借用期间不触发同步窗口过程。
    unsafe {
        let Some(s) = state(hwnd) else { return };
        if s.hidden_for_fullscreen {
            let _ = KillTimer(Some(hwnd), LIVE_TIMER);
            s.live_timer_period = 0;
            return;
        }
        let now = Instant::now();
        let wall = chrono::Local::now();
        let mut next = clock_delay(&s.spec, &s.view, wall);
        let mut add = |delay| next = Some(next.map_or(delay, |old| old.min(delay)));
        if let Some(delay) = s.live_runtime.caret_delay(now) {
            add(delay);
        }
        if streaming(&s.spec, &s.view) {
            if s.live_runtime.phase.is_none() {
                s.live_runtime.phase = Some(phase());
            }
            add(120 - (mochi_core::jstime::now_millis() % 120) as u32);
        } else {
            s.live_runtime.phase = None;
        }
        if let Some(until) = s.spotlight_until {
            add(until
                .saturating_duration_since(now)
                .as_millis()
                .clamp(1, u32::MAX as u128) as u32);
        }
        let period = next.unwrap_or(0).max(if next.is_some() {
            USER_TIMER_MINIMUM
        } else {
            0
        });
        if period != s.live_timer_period {
            if period == 0 {
                let _ = KillTimer(Some(hwnd), LIVE_TIMER);
                s.live_timer_period = 0;
            } else if SetTimer(Some(hwnd), LIVE_TIMER, period, None) != 0 {
                s.live_timer_period = period;
            }
        }
    }
}

pub(super) fn tick(hwnd: HWND) {
    // SAFETY: 消费后立即停掉定时器，再为仍然存在的可见变化安排下一次截止时间。
    let repaint = unsafe {
        let _ = KillTimer(Some(hwnd), LIVE_TIMER);
        state(hwnd).is_some_and(|s| {
            s.live_timer_period = 0;
            let instant = Instant::now();
            let now = chrono::Local::now().timestamp();
            let clocks_changed = clock_nodes(&s.spec, &s.view).next().is_some()
                && (s.view.live.now == 0
                    || !same_clock_content(&s.spec, &s.view, s.view.live.now, now));
            if clock_nodes(&s.spec, &s.view).next().is_some() {
                s.view.live.now = now;
            }
            let caret = s.live_runtime.caret(instant);
            let caret_changed = caret != s.live_runtime.caret_visible;
            s.live_runtime.caret_visible = caret;
            let next_phase = streaming(&s.spec, &s.view).then(phase);
            let animation_changed = next_phase.is_some() && next_phase != s.live_runtime.phase;
            s.live_runtime.phase = next_phase;
            let expired = s.spotlight_until.is_some_and(|until| instant >= until);
            if expired {
                s.spotlight_until = None;
            }
            clocks_changed || caret_changed || animation_changed || expired
        })
    };
    if repaint {
        invalidate(hwnd);
    }
    sync(hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caret_uses_system_period_and_stops_when_unfocused_or_disabled() {
        let now = Instant::now();
        let mut runtime = Runtime::default();
        runtime.focus(true, 730, now, true);
        assert_eq!(runtime.caret_delay(now), Some(730));
        assert!(runtime.caret(now));
        assert!(!runtime.caret(now + std::time::Duration::from_millis(730)));
        runtime.focus(false, 730, now, false);
        assert_eq!(runtime.caret_delay(now), None);
        assert!(!runtime.caret(now));
        runtime.focus(true, u32::MAX, now, false);
        assert_eq!(runtime.caret_delay(now), None);
        assert!(runtime.caret(now + std::time::Duration::from_secs(30)));
    }
    #[test]
    fn clocks_use_visible_precision_and_ignore_static_or_invalid_formats() {
        let mut node = Node::new(Kind::Clock);
        assert_eq!(clock_step(&node), Some(1));
        node.target = "%H:%M".into();
        assert_eq!(clock_step(&node), Some(60));
        node.target = "%Y-%m-%d".into();
        assert_eq!(clock_step(&node), Some(86_400));
        node.target = "clock".into();
        assert_eq!(clock_step(&node), None);
        node.target = "%Q".into();
        assert_eq!(clock_step(&node), None);
    }
}
