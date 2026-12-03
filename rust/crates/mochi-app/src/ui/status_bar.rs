//! 格式化状态栏中的运行模式、资源用量和状态说明。
#[cfg(test)]
use super::theme;
use super::{
    draw::{Align, DrawList, TextStyle},
    layout::Rect,
    text,
    theme::Palette,
};
use crate::ui::interaction::HitList;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderMode {
    Software,
    /// D2D 的 DEFAULT 目标会优先尝试硬件，但驱动不可用时可能自行回退。
    #[default]
    HardwarePreferred,
}

impl RenderMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Software => mochi_i18n::text("surfaces.render.software"),
            Self::HardwarePreferred => mochi_i18n::text("surfaces.render.hardware"),
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Software => mochi_i18n::text("surfaces.render.software_detail"),
            Self::HardwarePreferred => mochi_i18n::text("surfaces.render.hardware_detail"),
        }
    }
}

/// 状态栏使用的资源快照。采样层故意不依赖这个 UI 类型，便于单独测试 Win32 读取。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResourceUsage {
    pub cpu_percent: Option<f32>,
    pub working_set_bytes: Option<u64>,
    pub private_bytes: Option<u64>,
    pub thread_count: Option<u32>,
    pub render_mode: RenderMode,
}

impl ResourceUsage {
    /// 状态栏上的短文案；线程数、渲染模式与私有内存留在悬浮信息中，避免挤压字数和产生调试噪音。
    pub fn compact_label(self) -> String {
        format!(
            "CPU {} · RAM {}",
            format_cpu(self.cpu_percent),
            format_megabytes(self.working_set_bytes),
        )
    }

    /// 资源提示显示进程 CPU、工作集、私有内存、线程数和渲染模式。
    pub fn detail(self) -> String {
        mochi_i18n::message(
            "surfaces.status.resource_detail",
            &[
                ("cpu", format_cpu(self.cpu_percent)),
                ("working_set", format_megabytes(self.working_set_bytes)),
                ("private", format_megabytes(self.private_bytes)),
                (
                    "threads",
                    self.thread_count
                        .map(|value| {
                            mochi_i18n::message(
                                "surfaces.status.thread_detail",
                                &[("count", value.to_string())],
                            )
                        })
                        .unwrap_or_else(|| {
                            mochi_i18n::text("surfaces.status.threads_unknown").to_owned()
                        }),
                ),
                ("render", self.render_mode.detail().to_owned()),
            ],
        )
    }
}

fn format_cpu(value: Option<f32>) -> String {
    match value.filter(|value| value.is_finite()) {
        Some(value) if value < 10.0 => format!("{value:.1}%"),
        Some(value) => format!("{value:.0}%"),
        None => "--".to_owned(),
    }
}

fn format_megabytes(value: Option<u64>) -> String {
    let Some(value) = value else {
        return "--".to_owned();
    };
    let megabytes = value as f64 / (1024.0 * 1024.0);
    if megabytes >= 1024.0 {
        format!("{:.1}G", megabytes / 1024.0)
    } else {
        format!("{megabytes:.0}M")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    ScriptSecurity,
    Source,
    BlockMode,
    InlinePrediction,
    Annotations,
    CloudSync,
    Ai,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudSyncStatus {
    #[default]
    Off,
    Synced,
    Syncing,
    Offline,
    Conflict(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlinePredictionStatus {
    pub enabled: bool,
    pub running: bool,
    pub available: bool,
}

#[derive(Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    /// 资源短文案的盒子；不参与点击，供窗口层做悬浮详情命中。
    pub resource_rect: Option<Rect>,
    pub resource_detail: Option<String>,
    /// 字数盒子只用于布局验证和悬浮命中后的重排检查。
    pub counts_rect: Option<Rect>,
    /// 含脚本提示紧邻字符数左侧，点击进入安全设置。
    pub script_status_rect: Option<Rect>,
    /// 位于 CPU 资源信息左侧的预测运行状态。
    pub prediction_status_rect: Option<Rect>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries).first_at(x, y).map(|(_, h)| *h)
    }

    pub fn resource_detail_at(&self, x: f32, y: f32) -> Option<&str> {
        self.resource_rect
            .filter(|rect| rect.contains(x, y))
            .and(self.resource_detail.as_deref())
    }
}

/// 没有资源快照时保留原有调用接口，测试和离屏验证无需构造 Win32 数据。
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    counts: Option<(usize, usize)>,
    source: Option<bool>,
    annotations: Option<bool>,
    ai: bool,
    p: &Palette,
) -> Layout {
    paint_with_resources(list, area, counts, source, annotations, ai, None, None, p)
}

/// 绘制状态栏。资源区与字数区从 AI 按钮左侧反向分配，窄窗口空间不足时优先保留
/// 资源短文案并隐藏字数，任何情况下都不让文本盒子越过彼此或覆盖 AI 按钮。
pub fn paint_with_resources(
    list: &mut DrawList,
    area: Rect,
    counts: Option<(usize, usize)>,
    source: Option<bool>,
    annotations: Option<bool>,
    ai: bool,
    inline_prediction: Option<InlinePredictionStatus>,
    resources: Option<&ResourceUsage>,
    p: &Palette,
) -> Layout {
    paint_with_resources_and_script(
        list,
        area,
        counts,
        source,
        annotations,
        ai,
        inline_prediction,
        resources,
        false,
        p,
    )
}

pub fn paint_with_resources_and_script(
    list: &mut DrawList,
    area: Rect,
    counts: Option<(usize, usize)>,
    source: Option<bool>,
    annotations: Option<bool>,
    ai: bool,
    inline_prediction: Option<InlinePredictionStatus>,
    resources: Option<&ResourceUsage>,
    has_script: bool,
    p: &Palette,
) -> Layout {
    paint_with_sync(
        list,
        area,
        counts,
        source,
        annotations,
        ai,
        inline_prediction,
        resources,
        has_script,
        CloudSyncStatus::Off,
        true,
        p,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn paint_with_sync(
    list: &mut DrawList,
    area: Rect,
    counts: Option<(usize, usize)>,
    source: Option<bool>,
    annotations: Option<bool>,
    ai: bool,
    inline_prediction: Option<InlinePredictionStatus>,
    resources: Option<&ResourceUsage>,
    has_script: bool,
    cloud_sync: CloudSyncStatus,
    show_resource_text: bool,
    p: &Palette,
) -> Layout {
    let mut layout = Layout::default();
    list.push_clip(area);
    list.hline(area.left, area.right, area.top, p.border);
    let mut x = area.left + 16.0;
    let mut controls = Vec::new();
    if let Some(source) = source {
        controls.extend([
            (
                mochi_i18n::text("surfaces.status.source"),
                Hit::Source,
                source,
            ),
            (
                if super::editor_preferences::current().live_line_source {
                    mochi_i18n::text("surfaces.status.block_source")
                } else {
                    mochi_i18n::text("surfaces.status.visual")
                },
                Hit::BlockMode,
                !source,
            ),
        ]);
        if let Some(status) = inline_prediction {
            controls.push((
                if status.enabled {
                    mochi_i18n::text("surfaces.status.prediction_on")
                } else {
                    mochi_i18n::text("surfaces.status.prediction_off")
                },
                Hit::InlinePrediction,
                status.enabled,
            ));
        }
    }
    if let Some(visible) = annotations {
        controls.push((
            if visible {
                mochi_i18n::text("surfaces.status.hide_ink")
            } else {
                mochi_i18n::text("surfaces.status.show_ink")
            },
            Hit::Annotations,
            visible,
        ));
    }
    for (label, hit, on) in controls {
        let width = text::measure(label, TextStyle::Caption) + 12.0;
        let r = Rect::new(x, area.top + 1.0, x + width, area.bottom);
        // 给右侧的资源、字数和 AI 至少留出一块区域；窗口再窄时右侧会自行隐藏。
        if r.right > (area.right - 220.0).max(area.left) {
            break;
        }
        if on {
            list.rounded_rect(r, 3.0, p.selection_background_on(p.area_main_default));
        }
        list.text_aligned(
            r,
            label,
            TextStyle::Caption,
            if on { p.accent } else { p.muted },
            Align::Center,
        );
        layout.entries.push((r, hit));
        x += width + 6.0;
    }

    let ai_left = (area.right - 43.0).max(area.left);
    let ai_right = (area.right - 12.0).max(ai_left);
    let ai_rect = Rect::new(ai_left, area.top, ai_right, area.bottom);
    layout.entries.push((ai_rect, Hit::Ai));
    list.text_aligned(
        ai_rect,
        "AI",
        TextStyle::Caption,
        if ai { p.accent } else { p.muted },
        Align::Center,
    );

    let counts_label = counts
        .map(|(words, chars)| {
            let base = mochi_i18n::message(
                "surfaces.status.counts",
                &[("words", words.to_string()), ("chars", chars.to_string())],
            );
            if words > 0 {
                let mins = words.div_ceil(300);
                format!("{base} · 约 {mins} 分钟")
            } else {
                base
            }
        })
        .unwrap_or_default();
    let script_label = mochi_i18n::text("surfaces.status.script_loaded");
    let script_desired = if has_script {
        text::measure(script_label, TextStyle::Caption) + 12.0
    } else {
        0.0
    };
    let left_edge = (x + 8.0).min(area.right);
    let mut right = (ai_rect.left - 8.0).max(left_edge);

    // 极简资源指示器：默认收进一个绿色圆点/仪表图标（悬浮显示完整 CPU/RAM/线程/渲染模式），
    // 开启 developer.showResourceMetrics 时展开文本。
    if let Some(resource) = resources {
        if show_resource_text {
            let label = resource.compact_label();
            let desired = (text::measure(&label, TextStyle::Caption) + 12.0).clamp(78.0, 230.0);
            let counts_desired = script_desired
                + if counts_label.is_empty() {
                    0.0
                } else {
                    (text::measure(&counts_label, TextStyle::Caption) + 8.0).min(240.0)
                };
            let available = (right - left_edge).max(0.0);
            let show_both = (has_script || !counts_label.is_empty())
                && available >= desired + counts_desired + 8.0;
            let reserved_for_counts = if show_both {
                counts_desired + 8.0
            } else {
                script_desired.min(available)
            };
            let resource_max = (available - reserved_for_counts).max(0.0);
            if resource_max >= 78.0 {
                let width = desired.min(resource_max);
                let rect = Rect::new(right - width, area.top, right, area.bottom);
                if !rect.is_empty() && rect.left >= left_edge {
                    list.text_aligned(
                        rect,
                        text::ellipsize(&label, TextStyle::Caption, rect.width()),
                        TextStyle::Caption,
                        p.muted,
                        Align::Trailing,
                    );
                    layout.resource_rect = Some(rect);
                    layout.resource_detail = Some(resource.detail());
                    right = (rect.left - 8.0).max(left_edge);
                }
            }
        } else if right - left_edge >= 24.0 {
            let rect = Rect::new(right - 18.0, area.top, right, area.bottom);
            let dot = Rect::from_size(
                rect.left + 5.0,
                (rect.top + rect.bottom - 8.0) * 0.5,
                8.0,
                8.0,
            );
            list.rounded_rect(dot, 4.0, 0x34A853);
            layout.resource_rect = Some(rect);
            layout.resource_detail = Some(resource.detail());
            right = (rect.left - 6.0).max(left_edge);
        }
    }

    // 云同步实时状态胶囊（已同步 / 同步中 / 离线 / 存在冲突点击处理）。
    if cloud_sync != CloudSyncStatus::Off && right > left_edge + 56.0 {
        let (sync_label, sync_color, is_conflict) = match cloud_sync {
            CloudSyncStatus::Off => (String::new(), p.muted, false),
            CloudSyncStatus::Synced => ("☁ 已同步".to_string(), p.muted, false),
            CloudSyncStatus::Syncing => ("☁ 同步中…".to_string(), p.accent, false),
            CloudSyncStatus::Offline => ("☁ 离线".to_string(), p.muted, false),
            CloudSyncStatus::Conflict(n) => (format!("⚠ 同步冲突 ({n}) 点击处理"), 0xD97706, true),
        };
        let label = sync_label;
        if !label.is_empty() {
            let desired = (text::measure(&label, TextStyle::Caption) + 12.0).min(180.0);
            if right - left_edge >= desired + 8.0 {
                let rect = Rect::new(right - desired, area.top + 3.0, right, area.bottom - 3.0);
                if is_conflict {
                    list.rounded_rect(rect, 4.0, p.selection_background_on(p.area_main_default));
                }
                list.text_aligned(
                    rect,
                    text::ellipsize(&label, TextStyle::Caption, rect.width()),
                    TextStyle::Caption,
                    sync_color,
                    Align::Center,
                );
                layout.entries.push((rect, Hit::CloudSync));
                right = (rect.left - 8.0).max(left_edge);
            }
        }
    }

    // 预测状态紧贴在 CPU 资源区左侧，仅在启用后出现动态状态（预测中 / 就绪）时显示；
    // 关闭或空闲状态已由左侧交互开关表达，避免状态栏重复。
    if let Some(status) = inline_prediction.filter(|s| s.enabled && (s.running || s.available)) {
        let label = if status.running {
            mochi_i18n::text("surfaces.status.prediction_running")
        } else {
            mochi_i18n::text("surfaces.status.prediction_ready")
        };
        let desired = text::measure(label, TextStyle::Caption) + 8.0;
        let available = (right - left_edge - script_desired).max(0.0);
        if available >= 64.0 {
            let width = desired.min(available);
            let rect = Rect::new(right - width, area.top, right, area.bottom);
            list.text_aligned(
                rect,
                text::ellipsize(label, TextStyle::Caption, rect.width()),
                TextStyle::Caption,
                p.accent,
                Align::Trailing,
            );
            layout.prediction_status_rect = Some(rect);
            right = (rect.left - 8.0).max(left_edge);
        }
    }

    let mut counts_left = left_edge;
    if has_script && right > left_edge {
        let available = right - left_edge;
        let counts_width = if !counts_label.is_empty() && available >= script_desired + 72.0 {
            (text::measure(&counts_label, TextStyle::Caption) + 8.0)
                .min((available - script_desired - 8.0).max(0.0))
        } else {
            0.0
        };
        let end = right - counts_width;
        let rect = Rect::new(
            (end - script_desired).max(left_edge),
            area.top,
            end,
            area.bottom,
        );
        list.text_aligned(
            rect,
            text::ellipsize(script_label, TextStyle::Caption, rect.width()),
            TextStyle::Caption,
            p.accent,
            Align::Trailing,
        );
        layout.script_status_rect = Some(rect);
        layout.entries.push((rect, Hit::ScriptSecurity));
        counts_left = (rect.right + 8.0).min(right);
    }
    if !counts_label.is_empty() && right > counts_left {
        let rect = Rect::new(counts_left, area.top, right, area.bottom);
        if !rect.is_empty() {
            list.text_aligned(
                rect,
                text::ellipsize(&counts_label, TextStyle::Caption, rect.width()),
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
            layout.counts_rect = Some(rect);
        }
    }
    list.pop_clip();
    layout
}

/// 资源短文案的悬浮详情。调用方应在普通状态栏绘制之后调用，
/// 这样详情框可以浮在状态栏上方而不会被状态栏自己的 clip 截掉。
pub fn paint_resource_tooltip(
    list: &mut DrawList,
    viewport: Rect,
    anchor: Rect,
    detail: &str,
    p: &Palette,
) {
    const HEIGHT: f32 = 34.0;
    const GAP: f32 = 6.0;
    let available = (viewport.width() - 16.0).max(0.0);
    if available < 80.0 || detail.is_empty() {
        return;
    }
    let width = (text::measure(detail, TextStyle::Caption) + 24.0)
        .min(520.0)
        .min(available)
        .max(80.0);
    let left_min = viewport.left + 8.0;
    let left_max = (viewport.right - 8.0 - width).max(left_min);
    let left = (anchor.right - width).clamp(left_min, left_max);
    let top = anchor.top - HEIGHT - GAP;
    if top < viewport.top {
        return;
    }
    let rect = Rect::new(left, top, left + width, top + HEIGHT);
    list.popover_surface(rect, 6.0, p);
    list.text_aligned(
        Rect::new(rect.left + 12.0, rect.top, rect.right - 12.0, rect.bottom),
        text::ellipsize(detail, TextStyle::Caption, rect.width() - 24.0),
        TextStyle::Caption,
        p.foreground,
        Align::Center,
    );
}

pub use super::toast::Toast;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_document_tabs_do_not_offer_editor_or_pdf_actions() {
        let mut list = DrawList::new();
        let layout = paint(
            &mut list,
            Rect::new(0.0, 0.0, 800.0, 24.0),
            None,
            None,
            None,
            false,
            theme::tokens().palette(false),
        );
        assert_eq!(layout.entries.len(), 1);
        assert!(layout.entries.iter().all(|(_, hit)| *hit == Hit::Ai));
    }

    #[test]
    fn resource_and_counts_boxes_do_not_overlap_in_a_wide_bar() {
        let mut list = DrawList::new();
        let usage = ResourceUsage {
            cpu_percent: Some(2.5),
            working_set_bytes: Some(48 * 1024 * 1024),
            private_bytes: Some(42 * 1024 * 1024),
            thread_count: Some(12),
            render_mode: RenderMode::Software,
        };
        let layout = paint_with_resources(
            &mut list,
            Rect::new(0.0, 0.0, 900.0, 24.0),
            Some((120, 240)),
            Some(false),
            None,
            true,
            None,
            Some(&usage),
            theme::tokens().palette(false),
        );
        if let (Some(resource), Some(counts)) = (layout.resource_rect, layout.counts_rect) {
            assert!(resource.intersect(&counts).is_empty());
        }
        assert!(layout
            .resource_detail_at(layout.resource_rect.unwrap().left, 12.0)
            .is_some());
        assert!(list.finish().is_ok());
    }

    #[test]
    fn script_warning_precedes_character_counts_and_links_to_security() {
        let mut list = DrawList::new();
        let layout = paint_with_resources_and_script(
            &mut list,
            Rect::new(0.0, 0.0, 1200.0, 24.0),
            Some((120, 240)),
            Some(false),
            None,
            true,
            None,
            None,
            true,
            theme::tokens().palette(false),
        );
        let script = layout.script_status_rect.unwrap();
        let counts = layout.counts_rect.unwrap();
        assert!(script.right <= counts.left);
        assert_eq!(
            layout.hit(script.left + 1.0, 12.0),
            Some(Hit::ScriptSecurity)
        );
        assert!(list.cmds().iter().any(|command| matches!(command,
            crate::ui::draw::DrawCmd::Text { text, .. } if text == "文档已加载脚本")));
        assert!(list.finish().is_ok());

        let mut list = DrawList::new();
        let layout = paint_with_resources_and_script(
            &mut list,
            Rect::new(0.0, 0.0, 1200.0, 24.0),
            Some((120, 240)),
            Some(false),
            None,
            true,
            None,
            None,
            false,
            theme::tokens().palette(false),
        );
        assert!(layout.script_status_rect.is_none());
    }

    #[test]
    fn narrow_bar_hides_or_ellipsizes_without_crossing_ai() {
        let mut list = DrawList::new();
        let usage = ResourceUsage {
            cpu_percent: None,
            working_set_bytes: Some(48 * 1024 * 1024),
            private_bytes: None,
            thread_count: Some(4),
            render_mode: RenderMode::HardwarePreferred,
        };
        let bar = Rect::new(0.0, 0.0, 300.0, 24.0);
        let layout = paint_with_resources(
            &mut list,
            bar,
            Some((120, 240)),
            Some(false),
            Some(false),
            true,
            None,
            Some(&usage),
            theme::tokens().palette(false),
        );
        let ai = layout
            .entries
            .iter()
            .find(|(_, hit)| *hit == Hit::Ai)
            .map(|(rect, _)| *rect)
            .unwrap();
        if let Some(resource) = layout.resource_rect {
            assert!(resource.right <= ai.left);
            assert!(resource.left >= bar.left);
        }
        if let Some(counts) = layout.counts_rect {
            assert!(counts.right <= ai.left);
            assert!(counts.left >= bar.left);
        }
        assert!(list.finish().is_ok());
    }

    #[test]
    fn inline_prediction_toggle_follows_wysiwyg_and_running_state_precedes_cpu() {
        let mut list = DrawList::new();
        let usage = ResourceUsage {
            cpu_percent: Some(1.5),
            working_set_bytes: Some(64 * 1024 * 1024),
            private_bytes: Some(60 * 1024 * 1024),
            thread_count: Some(8),
            render_mode: RenderMode::HardwarePreferred,
        };
        let status = InlinePredictionStatus {
            enabled: true,
            running: true,
            available: false,
        };
        let layout = paint_with_resources(
            &mut list,
            Rect::new(0.0, 0.0, 1200.0, 24.0),
            Some((10, 20)),
            Some(false),
            None,
            true,
            Some(status),
            Some(&usage),
            theme::tokens().palette(false),
        );
        let block = layout
            .entries
            .iter()
            .find(|(_, hit)| *hit == Hit::BlockMode)
            .map(|(rect, _)| *rect)
            .unwrap();
        let toggle = layout
            .entries
            .iter()
            .find(|(_, hit)| *hit == Hit::InlinePrediction)
            .map(|(rect, _)| *rect)
            .unwrap();
        assert!(toggle.left >= block.right);
        let prediction = layout.prediction_status_rect.unwrap();
        let resource = layout.resource_rect.unwrap();
        assert!(prediction.right <= resource.left);
        assert!(list.cmds().iter().any(|command| matches!(
            command,
            crate::ui::draw::DrawCmd::Text { text, color, .. }
                if text == "AI 预测中…" && *color == theme::tokens().palette(false).accent
        )));
        assert_eq!(
            layout.hit(toggle.left + 1.0, 12.0),
            Some(Hit::InlinePrediction)
        );
        assert!(list.finish().is_ok());
    }
}
