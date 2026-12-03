//! 维护状态栏所需的资源使用情况和字数统计状态。
use super::*;

/// 可见的资源数值每 5 秒采样一次；仅显示指示点时暂停采样。
pub(super) const RESOURCE_SAMPLE_ACTIVE_MS: u32 = 5_000;
const RESOURCE_CPU_BASELINE_MAX_AGE_MS: u64 = RESOURCE_SAMPLE_ACTIVE_MS as u64 * 2;
/// 文字统计仍在 UI 线程计算，但让连续输入合并成一次全文扫描。
pub(super) const WORD_COUNT_DEBOUNCE_MS: u32 = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeKind {
    /// 操作已有就地反馈，不创建全局卡片或通知记录。
    Silent,
    Activity,
    Error,
    ToastOnly,
}

pub(super) struct State {
    pub layout: crate::ui::status_bar::Layout,
    pub stats: Option<(PathBuf, usize, usize)>,
    pub toast: crate::ui::status_bar::Toast,
    /// 独立覆盖层：查看通知不能替换下层尚未提交的编辑弹窗。
    pub details: Option<crate::ui::toast_details::Details>,
    pub timer: Option<u32>,
    toast_hover: bool,
    toast_paused_remaining: Option<i64>,
    pub(super) resources: resource_usage::Sampler,
    resource_timer: Option<u32>,
    resource_timer_armed: bool,
    resource_sampling_active: bool,
    word_count_timer: Option<u32>,
    word_count_pending: bool,
    resource_hover: bool,
    last_status: String,
    pub(super) notification_category:
        Option<(String, crate::ui::notifications::Category, NoticeKind)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            layout: Default::default(),
            stats: None,
            toast: Default::default(),
            details: None,
            timer: None,
            toast_hover: false,
            toast_paused_remaining: None,
            resources: resource_usage::Sampler::new(),
            resource_timer: None,
            resource_timer_armed: false,
            resource_sampling_active: false,
            word_count_timer: None,
            word_count_pending: false,
            resource_hover: false,
            last_status: String::new(),
            notification_category: None,
        }
    }
}

impl State {
    fn replace_toast(&mut self, toast: crate::ui::status_bar::Toast, delay: Option<u32>) {
        self.toast = toast;
        self.timer = delay;
        self.toast_hover = false;
        self.toast_paused_remaining = None;
    }

    fn pause_toast(&mut self, hovered: bool, now: i64) -> bool {
        let changed = self.toast_hover != hovered;
        self.toast_hover = hovered;
        if self.toast.message.is_empty() || self.toast.is_progress() {
            return changed;
        }
        let paused = hovered || self.details.is_some();
        if paused {
            if self.toast_paused_remaining.is_none() && now < self.toast.expires {
                self.toast_paused_remaining = Some(self.toast.expires - now);
                self.toast.expires = i64::MAX;
                self.timer = None;
            }
        } else if let Some(remaining) = self.toast_paused_remaining.take() {
            self.toast.expires = now.saturating_add(remaining);
            self.timer = Some(remaining.clamp(1, i64::from(u32::MAX)) as u32);
        }
        changed
    }

    pub(super) fn last_status_text(&self) -> &str {
        &self.last_status
    }

    /// 内容变了之后调用；真正的全文扫描由一次性计时器触发。
    pub(super) fn invalidate_word_count(&mut self) {
        // 保留同一文件的旧快照，连续输入时状态栏不会先闪成空白；计时器到点
        // 再用当前文本替换它。文件切换由 paint_status 另行清掉不匹配的快照。
        self.word_count_pending = true;
        // 这是对现有一次性 SetTimer 的重设请求。即使上一次请求已经被窗口层
        // 取走、但 WM_TIMER 尚未到达，这里也会让下一次 after_input 把它重置。
        self.word_count_timer = Some(WORD_COUNT_DEBOUNCE_MS);
    }

    /// 状态栏绘制时调用，兼容旧的 `stats = None` 失效点。
    pub(super) fn queue_word_count(&mut self) {
        // `word_count_timer` 被窗口层取走后，实际 Win32 计时器仍然在跑；
        // 不能因为鼠标移动触发的重绘而再次排队，把截止时间无限往后推。
        if !self.word_count_pending {
            self.word_count_pending = true;
            self.word_count_timer = Some(WORD_COUNT_DEBOUNCE_MS);
        }
    }

    pub(super) fn word_count_timer_request(&mut self) -> Option<u32> {
        self.word_count_timer.take()
    }

    fn update_resource_hover(&mut self, x: f32, y: f32) -> bool {
        let hovered = self.layout.resource_detail_at(x, y).is_some();
        let changed = hovered != self.resource_hover;
        self.resource_hover = hovered;
        changed
    }

    fn show_resource_text(&self) -> bool {
        crate::ui::settings_values::boolean("developer.showResourceMetrics", false)
    }

    fn resource_metrics_visible(
        &self,
        show_resource_text: bool,
        resource_detail_visible: bool,
    ) -> bool {
        self.layout.resource_rect.is_some() && (show_resource_text || resource_detail_visible)
    }

    fn resource_display_signature(
        &self,
        show_resource_text: bool,
        resource_detail_visible: bool,
    ) -> Option<(String, String)> {
        if !self.resource_metrics_visible(show_resource_text, resource_detail_visible) {
            return None;
        }
        let resource = self.resource_usage()?;
        Some((
            if show_resource_text {
                resource.compact_label()
            } else {
                String::new()
            },
            if resource_detail_visible {
                resource.detail()
            } else {
                String::new()
            },
        ))
    }

    fn resource_timer_request(
        &mut self,
        window_visible: bool,
        show_resource_text: bool,
        resource_detail_visible: bool,
    ) -> Option<u32> {
        let should_sample = window_visible
            && self.resource_metrics_visible(show_resource_text, resource_detail_visible);
        if !should_sample {
            if self.resource_sampling_active {
                self.resources.reset_cpu_baseline();
            }
            self.resource_sampling_active = false;
            self.resource_timer_armed = false;
            return None;
        }
        self.resources
            .reset_stale_cpu_baseline(std::time::Duration::from_millis(
                RESOURCE_CPU_BASELINE_MAX_AGE_MS,
            ));
        if !self.resource_sampling_active {
            self.resource_sampling_active = true;
        }
        if self.resource_timer_armed {
            return None;
        }
        self.resource_timer_armed = true;
        Some(
            self.resource_timer
                .take()
                .unwrap_or(RESOURCE_SAMPLE_ACTIVE_MS),
        )
    }

    fn resource_usage(&self) -> Option<crate::ui::status_bar::ResourceUsage> {
        let snapshot = self.resources.snapshot()?;
        Some(crate::ui::status_bar::ResourceUsage {
            cpu_percent: snapshot.cpu_percent,
            working_set_bytes: snapshot.working_set_bytes,
            private_bytes: snapshot.private_bytes,
            thread_count: snapshot.thread_count,
            render_mode: render_mode(),
        })
    }
}

#[cfg(test)]
mod resource_sampling_tests {
    use super::*;

    #[test]
    fn resource_sampling_requires_visible_values_or_hover_details() {
        let mut state = State::default();
        assert!(!state.resource_metrics_visible(false, false));
        assert!(!state.resource_metrics_visible(true, false));

        state.layout.resource_rect = Some(Rect::from_size(0.0, 0.0, 18.0, 16.0));
        assert!(!state.resource_metrics_visible(false, false));
        assert!(state.resource_metrics_visible(true, false));

        state.resource_hover = true;
        assert!(state.resource_metrics_visible(false, true));
    }

    #[test]
    fn resource_timer_stops_and_rearms_with_metric_visibility() {
        let mut state = State::default();
        state.layout.resource_rect = Some(Rect::from_size(0.0, 0.0, 18.0, 16.0));

        assert_eq!(state.resource_timer_request(true, false, false), None);
        state.resource_hover = true;
        assert_eq!(
            state.resource_timer_request(true, false, true),
            Some(RESOURCE_SAMPLE_ACTIVE_MS)
        );
        assert_eq!(state.resource_timer_request(true, false, true), None);

        state.resource_hover = false;
        assert_eq!(state.resource_timer_request(true, false, false), None);
        state.resource_hover = true;
        assert_eq!(
            state.resource_timer_request(true, false, true),
            Some(RESOURCE_SAMPLE_ACTIVE_MS)
        );
    }
}

fn render_mode() -> crate::ui::status_bar::RenderMode {
    if crate::gfx::low_memory_mode() {
        crate::ui::status_bar::RenderMode::Software
    } else {
        // D2D 的 DEFAULT 目标可能在驱动不可用时自行回退；没有 API 确认时，
        // 文案明确说“硬件优先”，不把它误报成已经使用 GPU。
        crate::ui::status_bar::RenderMode::HardwarePreferred
    }
}

impl App {
    /// 卡片绘制和所有指针入口共用同一个右上角锚点。
    pub(super) fn toast_area_for_chrome(&self, chrome: &Chrome) -> Rect {
        let viewport = self.renderer.viewport();
        Rect::new(
            viewport.left,
            chrome
                .tree
                .rect(chrome.title_bar)
                .bottom
                .max(chrome.tree.rect(chrome.tab_bar).bottom)
                .max(self.toolbar_area.bottom)
                .max(self.workspace_toolbar_bottom())
                .max(chrome.tree.rect(chrome.right_sidebar_toolbar).bottom),
            viewport.right,
            viewport.bottom,
        )
    }

    fn toast_layout(&mut self) -> crate::ui::toast::Layout {
        let chrome = self.build_chrome();
        self.status_bar
            .toast
            .layout(self.toast_area_for_chrome(&chrome), Self::now_ms())
    }

    pub(super) fn toast_hit(&mut self, x: f32, y: f32) -> Option<crate::ui::toast::Hit> {
        self.toast_layout().hit(x, y)
    }

    pub(super) fn toast_overlay_blocks_pointer(&mut self, x: f32, y: f32) -> bool {
        self.status_bar.details.is_some() || self.toast_hit(x, y).is_some()
    }

    pub(super) fn toast_overlay_feedback_rect(&mut self, x: f32, y: f32) -> Option<Rect> {
        if let Some(details) = self.status_bar.details.as_ref() {
            let layout = details.layout(self.renderer.viewport());
            return [layout.close, layout.copy, layout.close_button]
                .into_iter()
                .find(|rect| rect.contains(x, y));
        }
        let layout = self.toast_layout();
        [layout.action, layout.details, layout.close]
            .into_iter()
            .flatten()
            .find(|rect| rect.contains(x, y))
    }

    pub(super) fn toast_overlay_cursor(&mut self, x: f32, y: f32) -> Option<PCWSTR> {
        use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND};
        if let Some(details) = self.status_bar.details.as_ref() {
            return Some(match details.hit(self.renderer.viewport(), x, y) {
                Some(
                    crate::ui::toast_details::Hit::Close | crate::ui::toast_details::Hit::Copy,
                ) => IDC_HAND,
                _ => IDC_ARROW,
            });
        }
        self.toast_hit(x, y).map(|hit| match hit {
            crate::ui::toast::Hit::Details
            | crate::ui::toast::Hit::Action
            | crate::ui::toast::Hit::Close => IDC_HAND,
            crate::ui::toast::Hit::Body => IDC_ARROW,
        })
    }

    pub(super) fn toast_overlay_click(&mut self, x: f32, y: f32) -> bool {
        if self.toast_overlay_blocks_pointer(x, y) {
            self.commands.pressed = None;
            self.cancel_tab_close_press();
        }
        if let Some(details) = self.status_bar.details.as_mut() {
            let hit = details.hit(self.renderer.viewport(), x, y);
            if let Some(hit) = hit {
                details.focus = hit;
                self.toast_details_action(hit);
            }
            return true;
        }
        let Some(hit) = self.toast_hit(x, y) else {
            return false;
        };
        match hit {
            crate::ui::toast::Hit::Details => {
                self.sync_input_scopes();
                self.status_bar.details = Some(crate::ui::toast_details::Details::new(
                    self.status_bar.toast.message.clone(),
                    self.status_bar.toast.error,
                    self.status_bar.toast.progress,
                ));
                self.clear_link_preview();
                self.cancel_menu_hover();
                self.status_bar.pause_toast(true, Self::now_ms());
                self.sync_input_scopes();
            }
            crate::ui::toast::Hit::Action => {
                if let Some((_, action)) = self.status_bar.toast.action.clone() {
                    match action {
                        crate::ui::toast::ToastAction::RevealInExplorer(path) => {
                            if !platform::show_item_in_folder(&path.to_string_lossy()) {
                                platform::show_in_explorer(&path);
                            }
                        }
                    }
                }
                self.status_bar.replace_toast(Default::default(), None);
            }
            crate::ui::toast::Hit::Close => {
                self.status_bar.replace_toast(Default::default(), None);
            }
            crate::ui::toast::Hit::Body => {}
        }
        true
    }

    pub(super) fn toast_details_action(&mut self, hit: crate::ui::toast_details::Hit) {
        use crate::ui::toast_details::Hit;
        match hit {
            Hit::Close | Hit::Backdrop => {
                self.status_bar.details = None;
                let hovered = self
                    .window_motion
                    .pointer_pos
                    .is_some_and(|(x, y)| self.toast_hit(x, y).is_some());
                self.status_bar.pause_toast(hovered, Self::now_ms());
                self.sync_input_scopes();
            }
            Hit::Copy => {
                let Some(details) = self.status_bar.details.as_ref() else {
                    return;
                };
                if !platform::copy_to_clipboard(&details.message) {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::text("app.common.copy_failed"),
                    );
                }
            }
            Hit::Body => {}
        }
    }

    pub(super) fn toast_overlay_pointer(&mut self, x: f32, y: f32) -> Option<bool> {
        let hit = self.toast_hit(x, y);
        let mut changed = self.status_bar.pause_toast(hit.is_some(), Self::now_ms());
        let modal = self.status_bar.details.is_some();
        if let Some(details) = self.status_bar.details.as_mut() {
            let hover = details.hit(self.renderer.viewport(), x, y);
            changed |= details.hover != hover;
            details.hover = hover;
        }
        if modal || hit.is_some() {
            self.window_motion.pointer_pos = Some((x, y));
            self.cancel_menu_hover();
            changed |= self.clear_link_preview();
            let feedback = self.toast_overlay_feedback_rect(x, y);
            changed |= self.window_motion.pointer(feedback);
            Some(changed)
        } else {
            if changed {
                self.invalidate_main();
            }
            None
        }
    }

    pub(super) fn toast_pointer_leave(&mut self) -> bool {
        let changed = self.status_bar.pause_toast(false, Self::now_ms());
        self.status_bar
            .details
            .as_mut()
            .is_some_and(|details| details.hover.take().is_some())
            || changed
    }

    /// 旧提示的原生计时消息可能已经入队，只按当前提示自己的截止时间清理。
    pub(super) fn on_toast_timer(&mut self) {
        if self.status_bar.toast.is_progress() || self.status_bar.toast.message.is_empty() {
            return;
        }
        if self.status_bar.toast_hover || self.status_bar.details.is_some() {
            let hovered = self.status_bar.toast_hover;
            self.status_bar.pause_toast(hovered, Self::now_ms());
            return;
        }
        let remaining = self.status_bar.toast.expires.saturating_sub(Self::now_ms());
        if remaining > 0 {
            self.status_bar.timer = Some(remaining.min(i64::from(u32::MAX)) as u32);
        } else {
            self.status_bar.replace_toast(Default::default(), None);
        }
    }

    /// 更新普通操作状态，不弹出卡片、不写入通知中心，也不覆盖正在显示的错误。
    pub(super) fn set_local_status(&mut self, message: impl Into<String>) {
        self.state.status_text = message.into();
        self.status_bar.last_status = self.state.status_text.clone();
    }

    /// 需要用户注意的操作结果须显式进入此通道；重复操作会重新启动计时器。
    pub(super) fn show_global_notice(&mut self, message: impl Into<String>) {
        self.show_global_notice_kind(
            crate::ui::notifications::Category::System,
            NoticeKind::Activity,
            message,
        );
    }

    pub(super) fn show_global_notice_in(
        &mut self,
        category: crate::ui::notifications::Category,
        message: impl Into<String>,
    ) {
        self.show_global_notice_kind(category, NoticeKind::Activity, message);
    }

    pub(super) fn show_global_error_in(
        &mut self,
        category: crate::ui::notifications::Category,
        message: impl Into<String>,
    ) {
        self.show_global_notice_kind(category, NoticeKind::Error, message);
    }

    pub(super) fn show_global_feedback_in(
        &mut self,
        category: crate::ui::notifications::Category,
        kind: NoticeKind,
        message: impl Into<String>,
    ) {
        self.show_global_notice_kind(category, kind, message);
    }

    fn show_global_notice_kind(
        &mut self,
        category: crate::ui::notifications::Category,
        kind: NoticeKind,
        message: impl Into<String>,
    ) {
        if kind == NoticeKind::Silent {
            return;
        }
        let message = message.into();
        if message.trim().is_empty() {
            return;
        }
        let level = if kind == NoticeKind::Error {
            "error"
        } else {
            "info"
        };
        let Some(message) = self.plugin_filter_notification(message, level) else {
            return;
        };
        self.record_status_notification(category, kind, &message);
        if !self.notification_category_enabled(category) {
            return;
        }
        self.state.status_text = message.clone();
        self.status_bar.last_status = message.clone();
        self.status_bar.notification_category = Some((message.clone(), category, kind));
        let duration = crate::ui::settings_values::number("general.toastDuration", 5000.0)
            .clamp(500.0, 10000.0) as u32;
        self.status_bar.replace_toast(
            crate::ui::status_bar::Toast {
                message,
                expires: Self::now_ms() + i64::from(duration),
                progress: None,
                error: kind == NoticeKind::Error,
                action: None,
            },
            Some(duration),
        );
    }

    pub(super) fn show_export_completed_toast(&mut self, path: &Path) {
        self.show_global_notice_in(
            crate::ui::notifications::Category::Document,
            mochi_i18n::message(
                "app.export.saved_to",
                &[(
                    "path",
                    mochi_core::paths::to_native_separators(&path.to_string_lossy()),
                )],
            ),
        );
        if !self.status_bar.toast.message.is_empty() {
            let now = Self::now_ms();
            let delay_ms: u32 = 8_000;
            self.status_bar.toast.action = Some((
                mochi_i18n::text("ui.toast.open_folder").into(),
                crate::ui::toast::ToastAction::RevealInExplorer(path.to_path_buf()),
            ));
            self.status_bar.toast.expires = now + i64::from(delay_ms);
            self.status_bar.timer = Some(delay_ms);
        }
    }

    /// 展示后台任务的常驻进度提示。它和普通通知共用同一块右上角空间，因此不会
    /// 再额外叠一条横幅；`last_status` 同步更新，避免下一帧被通用状态提示覆盖。
    pub(super) fn show_global_progress(
        &mut self,
        message: impl Into<String>,
        processed: usize,
        total: usize,
    ) {
        let message = message.into();
        self.state.status_text = format!("{message} · {processed} / {total}");
        self.status_bar.last_status = self.state.status_text.clone();
        self.status_bar.replace_toast(
            crate::ui::status_bar::Toast::progress(message, processed, total),
            None,
        );
    }

    fn resource_detail_unblocked(&self) -> bool {
        self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && self.overlays.search.is_none()
            && self.overlays.command.is_none()
            && self.overlays.export_form.is_none()
            && self.overlays.image_preview.is_none()
            && self.commands.review.is_none()
            && !self.base_detail_open()
    }

    fn resource_detail_visible(&self) -> bool {
        self.status_bar.resource_hover
            && self.resource_detail_unblocked()
            && self
                .block_pointer
                .is_some_and(|(x, y)| self.status_bar.layout.resource_detail_at(x, y).is_some())
    }

    /// 供窗口过程把一次性资源刷新意图落成 `SetTimer`。
    pub(super) fn resource_timer_request(&mut self, visible: bool) -> Option<u32> {
        let show_resource_text = self.status_bar.show_resource_text();
        let resource_detail_visible = self.resource_detail_visible();
        self.status_bar
            .resource_timer_request(visible, show_resource_text, resource_detail_visible)
    }

    pub(super) fn on_resource_timer(&mut self, visible: bool) -> bool {
        self.status_bar.resource_timer_armed = false;
        let show_resource_text = self.status_bar.show_resource_text();
        let resource_detail_visible = self.resource_detail_visible();
        let should_sample = visible
            && self
                .status_bar
                .resource_metrics_visible(show_resource_text, resource_detail_visible);
        if !should_sample {
            self.status_bar.resource_timer = None;
            if self.status_bar.resource_sampling_active {
                self.status_bar.resources.reset_cpu_baseline();
            }
            self.status_bar.resource_sampling_active = false;
            return false;
        }

        let before = self
            .status_bar
            .resource_display_signature(show_resource_text, resource_detail_visible);
        self.status_bar
            .resources
            .reset_stale_cpu_baseline(std::time::Duration::from_millis(
                RESOURCE_CPU_BASELINE_MAX_AGE_MS,
            ));
        self.status_bar.resources.sample(resource_detail_visible);
        let after = self
            .status_bar
            .resource_display_signature(show_resource_text, resource_detail_visible);
        self.status_bar.resource_timer = Some(RESOURCE_SAMPLE_ACTIVE_MS);
        self.status_bar.resource_sampling_active = true;
        before != after
    }

    /// 供窗口过程把文字统计计时器到点转成一次全文扫描。
    pub(super) fn on_word_count_timer(&mut self) {
        self.status_bar.word_count_timer = None;
        self.status_bar.word_count_pending = false;
        let Some(path) = self.active_file_path() else {
            self.status_bar.stats = None;
            return;
        };
        let Some(buffer) = self.shell.active().and_then(|tab| tab.buffer()) else {
            self.status_bar.stats = None;
            return;
        };
        let text = buffer.text();
        self.status_bar.stats = Some((
            path,
            mochi_core::word_count::count_words(text),
            text.encode_utf16().count(),
        ));
    }

    /// 窗口层在鼠标移动时调用；状态栏本身没有独立的 Win32 窗口，
    /// 所以只记录是否悬停资源区并让窗口决定是否重画。
    pub(super) fn on_resource_hover(&mut self, x: f32, y: f32) -> bool {
        let plugin = self.plugin_status_hover(x, y);
        let changed = self.status_bar.update_resource_hover(x, y);
        if changed
            && self.status_bar.resource_hover
            && self.resource_detail_unblocked()
            && self.status_bar.layout.resource_detail_at(x, y).is_some()
        {
            self.status_bar.resources.request_thread_count();
        }
        changed | plugin
    }

    /// 在普通状态栏绘制完成后调用，画出工作集/私有内存/线程等完整信息。
    /// 详情框始终夹在客户区内，窗口太矮时静默隐藏，不遮挡主内容。
    pub(super) fn paint_resource_detail(&mut self, p: &Palette) {
        if !self.resource_detail_unblocked() {
            return;
        }
        if !self.status_bar.resource_hover {
            return;
        }
        let Some((x, y)) = self.block_pointer else {
            return;
        };
        let Some(detail) = self.status_bar.layout.resource_detail_at(x, y) else {
            return;
        };
        let Some(anchor) = self.status_bar.layout.resource_rect else {
            return;
        };
        crate::ui::status_bar::paint_resource_tooltip(
            &mut self.list,
            self.renderer.viewport(),
            anchor,
            detail,
            p,
        );
    }

    pub(super) fn paint_status(&mut self, chrome: &Chrome, p: &Palette) {
        // 状态文字可来自编辑、导航和设置的常规操作；绘制不再隐式发布通知。
        // 失败、阻断和重要后台结果由发生处显式调用 show_global_*。
        if self.status_bar.last_status != self.state.status_text {
            self.status_bar.last_status = self.state.status_text.clone();
        }
        self.status_bar.layout = Default::default();
        if chrome.tree.is_hidden(chrome.status_bar) {
            return;
        }
        if !self.status_bar.resources.has_sampled() {
            // 首次只在可见状态栏绘制时读取本进程指标；低频快照从采样器启动。
            self.status_bar.resources.sample(false);
        }
        let path = self.active_file_path();
        if self
            .status_bar
            .stats
            .as_ref()
            .is_some_and(|(p, _, _)| Some(p) != path.as_ref())
        {
            self.status_bar.stats = None;
            self.status_bar.word_count_pending = false;
        }
        if self.status_bar.stats.is_none()
            && path.is_some()
            && self.shell.active().and_then(|tab| tab.buffer()).is_some()
        {
            // 旧的编辑路径仍会直接把 stats 置空；在这里统一转成去抖请求。
            self.status_bar.queue_word_count();
        }
        let counts = self.status_bar.stats.as_ref().map(|(_, w, c)| (*w, *c));
        let source = self
            .shell
            .active()
            .filter(|t| t.buffer().is_some())
            .map(|t| t.source_mode());
        let annotations =
            self.shell.active().filter(|t| t.is_pdf()).map(|_| {
                crate::ui::settings_values::boolean("editorLayout.annotationsVisible", true)
            });
        let ai = ai_runtime::load_provider(&self.settings).is_some();
        let inline_prediction = source.map(|_| crate::ui::status_bar::InlinePredictionStatus {
            enabled: self.inline_completion_enabled(),
            running: self.inline_prediction_running(),
            available: self.inline_prediction_available(),
        });
        let resources = self.status_bar.resource_usage();
        let has_script =
            crate::ui::settings_values::boolean(mochi_core::script_security::STATUS_KEY, true)
                && self
                    .shell
                    .active()
                    .and_then(|tab| tab.buffer())
                    .is_some_and(|buffer| {
                        mochi_core::script_security::contains_script(buffer.text())
                    });
        let cloud_sync = self
            .cloud
            .worker
            .as_ref()
            .map(|w| {
                let snap = w.snapshot();
                if !snap.conflicts.is_empty() {
                    crate::ui::status_bar::CloudSyncStatus::Conflict(snap.conflicts.len())
                } else if matches!(snap.stage, crate::cloud_sync_runtime::Stage::Failed(_))
                    || (snap.paused
                        && !matches!(
                            snap.stage,
                            crate::cloud_sync_runtime::Stage::NotConnected
                                | crate::cloud_sync_runtime::Stage::Loading
                        ))
                {
                    crate::ui::status_bar::CloudSyncStatus::Offline
                } else if snap.activity.is_some() || snap.progress.is_some() {
                    crate::ui::status_bar::CloudSyncStatus::Syncing
                } else if matches!(snap.stage, crate::cloud_sync_runtime::Stage::Ready) {
                    crate::ui::status_bar::CloudSyncStatus::Synced
                } else {
                    crate::ui::status_bar::CloudSyncStatus::Off
                }
            })
            .unwrap_or(crate::ui::status_bar::CloudSyncStatus::Off);
        let show_resource_text = self.status_bar.show_resource_text();
        self.status_bar.layout = crate::ui::status_bar::paint_with_sync(
            &mut self.list,
            chrome.tree.rect(chrome.status_bar),
            counts,
            source,
            annotations,
            ai,
            inline_prediction,
            resources.as_ref(),
            has_script,
            cloud_sync,
            show_resource_text,
            p,
        );
        self.paint_plugin_status(chrome.tree.rect(chrome.status_bar), p);
    }

    pub(super) fn on_status_click(&mut self, x: f32, y: f32) {
        use crate::ui::status_bar::Hit;
        if self.plugin_status_click(x, y) {
            return;
        }
        match self.status_bar.layout.hit(x, y) {
            Some(Hit::ScriptSecurity) => self.open_document_script_security_settings(),
            Some(Hit::CloudSync) => self.open_settings(super::cloud_sync_settings::TAB),
            Some(Hit::Source) => self.toggle_source_mode(),
            Some(Hit::BlockMode) => {
                if self.shell.active().is_some_and(|t| t.source_mode()) {
                    self.toggle_source_mode();
                } else {
                    let enabled = !crate::ui::editor_preferences::current().live_line_source;
                    self.settings.set(
                        "app.editorLayout.liveLineSource",
                        if enabled { "true" } else { "false" },
                    );
                    let _ = self.settings.flush();
                    self.apply_setting_side_effects("editorLayout.liveLineSource");
                    self.state.status_text = if enabled {
                        mochi_i18n::text("app.editor.mode.current_block_source")
                    } else {
                        mochi_i18n::text("app.editor.mode.wysiwyg")
                    }
                    .into();
                }
            }
            Some(Hit::InlinePrediction) => {
                let enabled = !self.inline_completion_enabled();
                if let Err(error) = self.set_inline_completion_enabled(enabled) {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Assistant,
                        mochi_i18n::message(
                            "app.ai.prediction_settings_save_failed",
                            &[("error", error.to_string())],
                        ),
                    );
                }
            }
            Some(Hit::Annotations) => {
                let value =
                    !crate::ui::settings_values::boolean("editorLayout.annotationsVisible", true);
                self.settings.set(
                    "app.editorLayout.annotationsVisible",
                    if value { "true" } else { "false" },
                );
                let _ = self.settings.flush();
                self.apply_setting_side_effects("editorLayout.annotationsVisible");
            }
            Some(Hit::Ai) => self.open_settings("ai"),
            None => {}
        }
    }
}
