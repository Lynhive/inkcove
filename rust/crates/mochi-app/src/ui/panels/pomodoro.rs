use super::*;
use std::time::Instant;

pub const SECONDS: u64 = 25 * 60;
pub const PRESETS: [(u32, u32); 4] = [(25, 5), (50, 10), (45, 10), (15, 3)];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Focus,
    Break,
}

pub struct State {
    pub running: bool,
    /// 运行时的结束时刻。
    pub end_at: Option<Instant>,
    /// 暂停时剩下的秒数。
    pub remaining: u64,
    /// 当前阶段（专注 / 休息）。
    pub phase: Phase,
    /// 专注时长（分钟）。
    pub focus_minutes: u32,
    /// 休息时长（分钟）。
    pub break_minutes: u32,
    /// 绑定的日程待办或时间块 ID（例如 `tsk-...` / `ent-...` / `rtn-...@YYYY-MM-DD`）。
    pub bound_id: Option<String>,
    /// 绑定任务的展示标题。
    pub bound_title: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        State {
            running: false,
            end_at: None,
            remaining: SECONDS,
            phase: Phase::Focus,
            focus_minutes: 25,
            break_minutes: 5,
            bound_id: None,
            bound_title: None,
        }
    }
}

impl State {
    pub fn current_phase_minutes(&self) -> u32 {
        match self.phase {
            Phase::Focus => self.focus_minutes.max(1),
            Phase::Break => self.break_minutes.max(1),
        }
    }

    pub fn current_phase_seconds(&self) -> u64 {
        self.current_phase_minutes() as u64 * 60
    }

    pub fn remaining_now(&self) -> u64 {
        match (self.running, self.end_at) {
            (true, Some(end)) => end
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
                .ceil() as u64,
            _ => self.remaining,
        }
    }

    pub fn is_complete(&self) -> bool {
        !self.running && self.remaining == 0
    }

    pub fn start(&mut self) {
        if self.remaining == 0 {
            self.remaining = self.current_phase_seconds();
        }
        self.end_at = Some(Instant::now() + std::time::Duration::from_secs(self.remaining));
        self.running = true;
    }

    pub fn pause(&mut self) {
        self.remaining = self.remaining_now();
        self.running = false;
        self.end_at = None;
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.end_at = None;
        self.remaining = self.current_phase_seconds();
    }

    pub fn set_preset(&mut self, focus: u32, rest: u32) {
        self.focus_minutes = focus.clamp(1, 240);
        self.break_minutes = rest.clamp(1, 120);
        self.reset();
    }

    pub fn adjust_focus(&mut self, delta: i32) {
        self.focus_minutes = (self.focus_minutes as i32 + delta).clamp(5, 180) as u32;
        if self.phase == Phase::Focus {
            self.reset();
        }
    }

    pub fn adjust_break(&mut self, delta: i32) {
        self.break_minutes = (self.break_minutes as i32 + delta).clamp(1, 60) as u32;
        if self.phase == Phase::Break {
            self.reset();
        }
    }

    pub fn switch_phase(&mut self, phase: Phase) {
        if self.phase != phase {
            self.phase = phase;
            self.reset();
        }
    }

    pub fn bind_task(&mut self, id: String, title: String) {
        self.bound_id = Some(id);
        self.bound_title = Some(title);
    }

    pub fn unbind_task(&mut self) {
        self.bound_id = None;
        self.bound_title = None;
    }

    /// 计时器每 250ms 调一次。到点了就自动暂停并返回 `true`。
    pub fn tick(&mut self) -> bool {
        if self.running && self.remaining_now() == 0 {
            self.pause();
            return true;
        }
        false
    }
}

pub fn format_duration(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Toggle,
    Reset,
    SwitchPhase(Phase),
    SelectPreset(u32, u32),
    AdjustFocus(i32),
    AdjustBreak(i32),
    UnbindTask,
}

/// 默认状态布局（供外部快速调用及向后兼容）。
pub fn layout(area: Rect) -> Vec<(Rect, Hit)> {
    layout_for(area, &State::default())
}

/// 根据当前状态（是否绑定了日程任务）计算命中区域。
pub fn layout_for(area: Rect, s: &State) -> Vec<(Rect, Hit)> {
    if area.is_empty() {
        return Vec::new();
    }
    let has_bound = s.bound_title.as_ref().is_some_and(|t| !t.trim().is_empty());
    let bound_extra = if has_bound { 36.0 } else { 0.0 };
    let block_h = 44.0
        + 12.0
        + 26.0
        + 8.0
        + 26.0
        + bound_extra
        + 14.0
        + 20.0
        + 10.0
        + 58.0
        + 28.0
        + 40.0
        + 20.0
        + 28.0
        + 12.0
        + 18.0
        + 24.0
        + 36.0;
    let top = ((area.top + area.bottom) / 2.0 - block_h / 2.0).max(area.top + 14.0);
    let cx = (area.left + area.right) / 2.0;

    let mut hits = Vec::new();

    // 阶段切换胶囊（专注 / 休息）
    let phase_y = top + 44.0 + 12.0 + 26.0 + 8.0;
    let seg_w = 148.0_f32.min((area.width() - 24.0).max(96.0));
    let half_w = (seg_w - 4.0) * 0.5;
    let seg_l = cx - seg_w * 0.5;
    hits.push((
        Rect::new(
            seg_l + 2.0,
            phase_y + 2.0,
            seg_l + 2.0 + half_w,
            phase_y + 24.0,
        ),
        Hit::SwitchPhase(Phase::Focus),
    ));
    hits.push((
        Rect::new(
            seg_l + 2.0 + half_w,
            phase_y + 2.0,
            seg_l + seg_w - 2.0,
            phase_y + 24.0,
        ),
        Hit::SwitchPhase(Phase::Break),
    ));

    let mut cursor_y = phase_y + 26.0;
    if has_bound {
        let card_w = (area.width() - 28.0).clamp(120.0, 260.0);
        let card_r = Rect::new(
            cx - card_w * 0.5,
            cursor_y + 8.0,
            cx + card_w * 0.5,
            cursor_y + 36.0,
        );
        hits.push((
            Rect::new(
                card_r.right - 24.0,
                card_r.top + 3.0,
                card_r.right - 4.0,
                card_r.bottom - 3.0,
            ),
            Hit::UnbindTask,
        ));
        cursor_y += bound_extra;
    }

    // 主按钮 min-w-28(112) h-10 + gap-3 + 方按钮 10×10
    let buttons_y = cursor_y + 14.0 + 20.0 + 10.0 + 58.0 + 28.0;
    let total = 112.0 + 12.0 + 40.0;
    let left = cx - total / 2.0;
    hits.push((
        Rect::new(left, buttons_y, left + 112.0, buttons_y + 40.0),
        Hit::Toggle,
    ));
    hits.push((
        Rect::new(left + 124.0, buttons_y, left + 164.0, buttons_y + 40.0),
        Hit::Reset,
    ));

    // 预设按钮行：25/5、50/10、45/10、15/3
    let preset_y = buttons_y + 40.0 + 20.0;
    let avail_w = (area.width() - 24.0).clamp(180.0, 268.0);
    let gap = 6.0;
    let chip_w = (avail_w - gap * (PRESETS.len() as f32 - 1.0)) / PRESETS.len() as f32;
    let mut px = cx - avail_w * 0.5;
    for (f, b) in PRESETS {
        hits.push((
            Rect::new(px, preset_y, px + chip_w, preset_y + 26.0),
            Hit::SelectPreset(f, b),
        ));
        px += chip_w + gap;
    }

    // 自定义微调行：上方小标题「专注 / 休息」，下方 [-][25m][+] 与 [-][5m][+]
    let custom_y = preset_y + 26.0 + 12.0 + 18.0;
    let group_gap = 12.0;
    let group_w = ((avail_w - group_gap) * 0.5).max(84.0);
    let g1_l = cx - group_w - group_gap * 0.5;
    let g2_l = cx + group_gap * 0.5;
    hits.push((
        Rect::new(g1_l, custom_y, g1_l + 24.0, custom_y + 24.0),
        Hit::AdjustFocus(-5),
    ));
    hits.push((
        Rect::new(
            g1_l + group_w - 24.0,
            custom_y,
            g1_l + group_w,
            custom_y + 24.0,
        ),
        Hit::AdjustFocus(5),
    ));
    hits.push((
        Rect::new(g2_l, custom_y, g2_l + 24.0, custom_y + 24.0),
        Hit::AdjustBreak(-1),
    ));
    hits.push((
        Rect::new(
            g2_l + group_w - 24.0,
            custom_y,
            g2_l + group_w,
            custom_y + 24.0,
        ),
        Hit::AdjustBreak(1),
    ));

    hits
}

pub fn paint(list: &mut DrawList, area: Rect, s: &State, lay: &[(Rect, Hit)], p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    let Some((toggle, _)) = lay.iter().find(|(_, h)| *h == Hit::Toggle) else {
        list.pop_clip();
        return;
    };
    let cx = (area.left + area.right) / 2.0;
    let phase_focus_rect = lay
        .iter()
        .find_map(|(r, h)| (*h == Hit::SwitchPhase(Phase::Focus)).then_some(*r));
    let top = phase_focus_rect
        .map(|r| r.top - 2.0 - (44.0 + 12.0 + 26.0 + 8.0))
        .unwrap_or(toggle.top - 220.0);

    let accent = if s.phase == Phase::Break {
        if theme::is_dark(p) {
            0x34D399
        } else {
            0x059669
        }
    } else {
        p.accent
    };

    // 图标圆
    let icon_box = Rect::new(cx - 22.0, top, cx + 22.0, top + 44.0);
    list.rounded_rect(
        icon_box,
        22.0,
        theme::mix(accent, p.area_assistant_default, 0.12),
    );
    list.icon_centered(icon_box, Icon::TIMER, 22.0, accent);

    let title_y = top + 44.0 + 12.0;
    list.text_aligned(
        Rect::new(area.left, title_y, area.right, title_y + 26.0),
        mochi_i18n::text("ui.panels.pomodoro.title"),
        TextStyle::Large,
        p.foreground,
        Align::Center,
    );

    // 阶段切换背景框
    if let (Some(f_r), Some(b_r)) = (
        phase_focus_rect,
        lay.iter()
            .find_map(|(r, h)| (*h == Hit::SwitchPhase(Phase::Break)).then_some(*r)),
    ) {
        let bar = Rect::new(
            f_r.left - 2.0,
            f_r.top - 2.0,
            b_r.right + 2.0,
            f_r.bottom + 2.0,
        );
        list.rounded_rect(bar, 7.0, p.surface_muted);
        for (r, phase, key) in [
            (f_r, Phase::Focus, "ui.panels.pomodoro.phase_focus"),
            (b_r, Phase::Break, "ui.panels.pomodoro.phase_break"),
        ] {
            let active = s.phase == phase;
            if active {
                list.rounded_rect(r, 5.5, p.surface_elevated);
                list.rounded_border(r, 5.5, p.border);
            }
            list.text_aligned(
                r,
                mochi_i18n::text(key),
                TextStyle::Tiny,
                if active { p.foreground } else { p.muted },
                Align::Center,
            );
        }
    }

    // 绑定任务卡片（若已绑定）
    if let Some(title) = s.bound_title.as_deref().filter(|t| !t.trim().is_empty()) {
        if let Some((unbind_r, _)) = lay.iter().find(|(_, h)| *h == Hit::UnbindTask) {
            let card_w = (area.width() - 28.0).clamp(120.0, 260.0);
            let card_r = Rect::new(
                cx - card_w * 0.5,
                unbind_r.top - 3.0,
                cx + card_w * 0.5,
                unbind_r.bottom + 3.0,
            );
            list.rounded_rect(card_r, 6.0, theme::mix(p.accent, p.surface_muted, 0.10));
            list.rounded_border(card_r, 6.0, theme::mix(p.accent, p.border, 0.35));
            let label = mochi_i18n::message(
                "ui.panels.pomodoro.bound_task",
                &[("title", title.to_owned())],
            );
            let tw = (unbind_r.left - (card_r.left + 8.0)).max(24.0);
            list.text_aligned(
                Rect::new(card_r.left + 8.0, card_r.top, unbind_r.left, card_r.bottom),
                text::ellipsize(&label, TextStyle::Tiny, tw),
                TextStyle::Tiny,
                p.foreground,
                Align::Leading,
            );
            list.icon_centered(*unbind_r, Icon::X, 11.0, p.muted);
        }
    }

    // 时长副标题 + 时钟大字
    let clock_bottom = toggle.top - 28.0;
    let clock_top = clock_bottom - 58.0;
    let subtitle_top = clock_top - 30.0;
    let dur_label = match s.phase {
        Phase::Focus => mochi_i18n::message(
            "ui.panels.pomodoro.focus_duration",
            &[("minutes", s.focus_minutes.to_string())],
        ),
        Phase::Break => mochi_i18n::message(
            "ui.panels.pomodoro.break_duration",
            &[("minutes", s.break_minutes.to_string())],
        ),
    };
    list.text_aligned(
        Rect::new(area.left, subtitle_top, area.right, subtitle_top + 20.0),
        dur_label,
        TextStyle::Label,
        p.muted,
        Align::Center,
    );

    let secs = if s.is_complete() {
        0
    } else {
        s.remaining_now()
    };
    list.text_run(
        Rect::new(area.left, clock_top, area.right, clock_bottom),
        format_duration(secs),
        TextStyle::Clock,
        p.foreground,
        Align::Center,
        Emphasis::Bold,
    );

    if s.is_complete() {
        let done_key = match s.phase {
            Phase::Focus => "ui.panels.pomodoro.completed",
            Phase::Break => "ui.panels.pomodoro.break_completed",
        };
        list.text_aligned(
            Rect::new(
                area.left,
                clock_bottom + 4.0,
                area.right,
                clock_bottom + 24.0,
            ),
            mochi_i18n::text(done_key),
            TextStyle::Tiny,
            accent,
            Align::Center,
        );
    }

    // 交互按钮绘制
    for (r, h) in lay {
        match h {
            Hit::Toggle => {
                list.glass_button(*r, 6.0, p, false);
                let label = if s.running {
                    mochi_i18n::text("ui.panels.pomodoro.pause")
                } else if s.is_complete() {
                    mochi_i18n::text("ui.panels.pomodoro.restart")
                } else {
                    mochi_i18n::text("ui.panels.pomodoro.start")
                };
                let icon = if s.running { Icon::PAUSE } else { Icon::PLAY };
                let w = 16.0 + 8.0 + text::measure(label, TextStyle::Label);
                let x = (r.left + r.right) / 2.0 - w / 2.0;
                list.icon_centered(
                    Rect::new(x, r.top, x + 16.0, r.bottom),
                    icon,
                    16.0,
                    p.button_foreground(),
                );
                list.text_run(
                    Rect::new(x + 24.0, r.top, r.right, r.bottom),
                    label,
                    TextStyle::Label,
                    p.button_foreground(),
                    Align::Leading,
                    Emphasis::Bold,
                );
            }
            Hit::Reset => {
                list.rounded_border(*r, 6.0, p.border);
                list.icon_centered(*r, Icon::ROTATE_CCW, 16.0, p.muted);
            }
            Hit::SelectPreset(f, b) => {
                let active = s.focus_minutes == *f && s.break_minutes == *b;
                list.rounded_rect(
                    *r,
                    5.5,
                    if active {
                        theme::mix(p.accent, p.surface_muted, 0.14)
                    } else {
                        p.surface_muted
                    },
                );
                list.rounded_border(*r, 5.5, if active { p.accent } else { p.border });
                list.text_aligned(
                    *r,
                    format!("{f}/{b}"),
                    TextStyle::Tiny,
                    if active { p.accent } else { p.muted },
                    Align::Center,
                );
            }
            Hit::AdjustFocus(d) | Hit::AdjustBreak(d) => {
                list.rounded_rect(*r, 5.0, p.surface_muted);
                list.rounded_border(*r, 5.0, p.border);
                list.text_aligned(
                    *r,
                    if *d < 0 { "−" } else { "+" },
                    TextStyle::Small,
                    p.foreground,
                    Align::Center,
                );
            }
            Hit::SwitchPhase(_) | Hit::UnbindTask => {}
        }
    }

    // 自定义微调上方小标题与中间的分钟数读数（独立两行排版，避免窄侧栏下与 +/- 按钮重叠）
    if let (Some(f_dec), Some(f_inc)) = (
        lay.iter()
            .find_map(|(r, h)| (*h == Hit::AdjustFocus(-5)).then_some(*r)),
        lay.iter()
            .find_map(|(r, h)| (*h == Hit::AdjustFocus(5)).then_some(*r)),
    ) {
        list.text_aligned(
            Rect::new(f_dec.left, f_dec.top - 18.0, f_inc.right, f_dec.top - 2.0),
            mochi_i18n::text("ui.panels.pomodoro.phase_focus"),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(f_dec.right + 2.0, f_dec.top, f_inc.left - 2.0, f_dec.bottom),
            format!("{}m", s.focus_minutes),
            TextStyle::Small,
            p.foreground,
            Align::Center,
        );
    }
    if let (Some(b_dec), Some(b_inc)) = (
        lay.iter()
            .find_map(|(r, h)| (*h == Hit::AdjustBreak(-1)).then_some(*r)),
        lay.iter()
            .find_map(|(r, h)| (*h == Hit::AdjustBreak(1)).then_some(*r)),
    ) {
        list.text_aligned(
            Rect::new(b_dec.left, b_dec.top - 18.0, b_inc.right, b_dec.top - 2.0),
            mochi_i18n::text("ui.panels.pomodoro.phase_break"),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(b_dec.right + 2.0, b_dec.top, b_inc.left - 2.0, b_dec.bottom),
            format!("{}m", s.break_minutes),
            TextStyle::Small,
            p.foreground,
            Align::Center,
        );
    }

    let footer_top = lay
        .iter()
        .find_map(|(r, h)| (*h == Hit::AdjustFocus(-5)).then_some(r.bottom + 14.0))
        .unwrap_or(toggle.bottom + 24.0);
    list.text_aligned(
        Rect::new(area.left, footer_top, area.right, footer_top + 18.0),
        mochi_i18n::text("ui.panels.pomodoro.keeps_running"),
        TextStyle::Caption,
        p.muted,
        Align::Center,
    );
    list.pop_clip();
}
