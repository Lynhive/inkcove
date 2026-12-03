//! 全局右上角通知卡片。完整消息始终留在状态中，卡片只负责有限的预览。

use std::path::PathBuf;

use super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text,
    theme::Palette,
};

pub const CARD_WIDTH: f32 = 360.0;
const MARGIN: f32 = 16.0;
const TEXT_LEFT: f32 = 42.0;
const TEXT_RIGHT: f32 = 42.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastAction {
    RevealInExplorer(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Details,
    Action,
    Close,
    /// 消费卡片空白处的点击，避免穿透到卡片下方的内容。
    Body,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Layout {
    pub card: Option<Rect>,
    pub details: Option<Rect>,
    pub action: Option<Rect>,
    pub close: Option<Rect>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if self.action.is_some_and(|rect| rect.contains(x, y)) {
            Some(Hit::Action)
        } else if self.details.is_some_and(|rect| rect.contains(x, y)) {
            Some(Hit::Details)
        } else if self.close.is_some_and(|rect| rect.contains(x, y)) {
            Some(Hit::Close)
        } else if self.card.is_some_and(|rect| rect.contains(x, y)) {
            Some(Hit::Body)
        } else {
            None
        }
    }
}

#[derive(Default)]
pub struct Toast {
    pub message: String,
    pub expires: i64,
    pub error: bool,
    /// `Some` 表示进行中的任务：不走自动消失计时器，直到任务自己给出结果。
    pub progress: Option<(usize, usize)>,
    pub action: Option<(String, ToastAction)>,
}

impl Toast {
    pub fn progress(message: impl Into<String>, processed: usize, total: usize) -> Self {
        Self {
            message: message.into(),
            expires: i64::MAX,
            error: false,
            progress: Some((processed, total)),
            action: None,
        }
    }

    pub fn is_progress(&self) -> bool {
        self.progress.is_some()
    }

    /// 绘制与命中使用同一份几何；窄窗口只缩小卡片，不改变右上角锚点。
    pub fn layout(&self, area: Rect, now: i64) -> Layout {
        if self.message.is_empty() || now >= self.expires {
            return Layout::default();
        }
        let has_action = self.action.is_some();
        let action_natural_w = self.action.as_ref().map_or(0.0, |(label, _)| {
            text::measure(label, TextStyle::Caption) + 20.0
        });
        let (source, _) = preview_source(&self.message);
        let preferred = (source
            .lines()
            .map(|line| text::measure(line, TextStyle::Label))
            .fold(0.0_f32, f32::max)
            + TEXT_LEFT
            + TEXT_RIGHT
            + 2.0)
            .max(if has_action {
                action_natural_w + 112.0
            } else {
                0.0
            });
        let minimum = if self.is_progress() {
            232.0
        } else if has_action {
            (action_natural_w + 112.0).clamp(240.0, CARD_WIDTH)
        } else {
            176.0
        };
        let width = preferred
            .clamp(minimum, CARD_WIDTH)
            .min((area.width() - MARGIN * 2.0).max(0.0));
        let available_height = (area.height() - MARGIN * 2.0).max(0.0);
        if width < 160.0 {
            return Layout::default();
        }
        let line_height = TextStyle::Label.line_height().max(22.0);
        let mut preview = preview_lines(&self.message, width - TEXT_LEFT - TEXT_RIGHT, 2);
        let mut height = preview_height(&preview, line_height, self.is_progress(), has_action);
        if height > available_height {
            preview = preview_lines(&self.message, width - TEXT_LEFT - TEXT_RIGHT, 1);
            height = preview_height(&preview, line_height, self.is_progress(), has_action);
        }
        // 空间不足时不生成越界的预览或控件。
        if height > available_height {
            return Layout::default();
        }
        let card = Rect::from_size(
            area.right - MARGIN - width,
            area.top + MARGIN,
            width,
            height,
        );
        let count_width = self.progress.map_or(0.0, |(done, total)| {
            text::measure(&format!("{done} / {total}"), TextStyle::Caption) + 12.0
        });
        let bottom = card.bottom - if self.is_progress() { 14.0 } else { 10.0 };
        let row_left = card.left + 12.0;
        let row_right = (card.right - 12.0 - count_width).max(row_left);
        let avail_row = (row_right - row_left).max(0.0);

        let (details, action) = match (preview.truncated, has_action) {
            (true, true) => {
                let details_want = text::measure(
                    mochi_i18n::text("surfaces.toast.details"),
                    TextStyle::Caption,
                ) + 16.0;
                let details_w = details_want
                    .min((avail_row * 0.42).max(44.0))
                    .min(avail_row);
                let details_rect = Rect::from_size(row_left, bottom - 24.0, details_w, 24.0);
                let rem = (row_right - (details_rect.right + 8.0)).max(0.0);
                let act_w = action_natural_w.min(rem);
                let act_rect = (act_w >= 36.0)
                    .then(|| Rect::from_size(details_rect.right + 8.0, bottom - 24.0, act_w, 24.0));
                (Some(details_rect), act_rect)
            }
            (true, false) => {
                let details_w = (text::measure(
                    mochi_i18n::text("surfaces.toast.details"),
                    TextStyle::Caption,
                ) + 16.0)
                    .min(avail_row);
                (
                    Some(Rect::from_size(row_left, bottom - 24.0, details_w, 24.0)),
                    None,
                )
            }
            (false, true) => {
                let act_w = action_natural_w.min(avail_row);
                let act_rect =
                    (act_w >= 24.0).then(|| Rect::from_size(row_left, bottom - 24.0, act_w, 24.0));
                (None, act_rect)
            }
            (false, false) => (None, None),
        };
        let close = Rect::from_size(card.right - 34.0, card.top + 8.0, 26.0, 26.0);
        Layout {
            card: Some(card),
            details,
            action,
            close: Some(close),
        }
    }

    pub fn hit(&self, area: Rect, now: i64, x: f32, y: f32) -> Option<Hit> {
        self.layout(area, now).hit(x, y)
    }

    pub fn paint(&self, list: &mut DrawList, area: Rect, now: i64, p: &Palette) {
        let layout = self.layout(area, now);
        let Some(card) = layout.card else {
            return;
        };
        let close = layout.close.expect("visible toast close button");
        let tone = if self.error { p.danger } else { p.muted };
        let icon = if self.error {
            Icon::ALERT_CIRCLE
        } else if self.is_progress() {
            Icon::LOADER2
        } else {
            Icon::INFO
        };

        list.popover_surface(card, 10.0, p);
        list.push_clip(card);
        list.icon_centered(
            Rect::from_size(card.left + 10.0, card.top + 11.0, 24.0, 24.0),
            icon,
            16.0,
            tone,
        );
        list.icon_centered(close, Icon::X, 14.0, p.muted);

        let footer = layout.details.is_some() || layout.action.is_some() || self.is_progress();
        let message_rect = Rect::new(
            card.left + TEXT_LEFT,
            card.top + 12.0,
            card.right - TEXT_RIGHT,
            card.bottom
                - 12.0
                - if footer { 28.0 } else { 0.0 }
                - if self.is_progress() { 6.0 } else { 0.0 },
        );
        let line_height = TextStyle::Label.line_height().max(22.0);
        let max_lines = if message_rect.height() + 0.1 >= line_height * 2.0 {
            2
        } else {
            1
        };
        for (index, line) in preview_lines(&self.message, message_rect.width(), max_lines)
            .lines
            .into_iter()
            .enumerate()
        {
            let top = message_rect.top + index as f32 * line_height;
            list.text(
                Rect::new(
                    message_rect.left,
                    top,
                    message_rect.right,
                    (top + line_height).min(message_rect.bottom),
                ),
                line,
                TextStyle::Label,
                p.foreground,
            );
        }

        if let Some(details) = layout.details {
            list.text_aligned(
                details,
                text::ellipsize(
                    mochi_i18n::text("surfaces.toast.details"),
                    TextStyle::Caption,
                    details.width(),
                ),
                TextStyle::Caption,
                p.accent_text(),
                Align::Center,
            );
        }
        if let (Some(action_rect), Some((label, _))) = (layout.action, self.action.as_ref()) {
            list.rounded_rect_alpha(action_rect, 6.0, p.accent, 0.12);
            list.rounded_border(action_rect, 6.0, p.border);
            list.text_aligned(
                action_rect,
                text::ellipsize(
                    label,
                    TextStyle::Caption,
                    (action_rect.width() - 12.0).max(0.0),
                ),
                TextStyle::Caption,
                p.accent_text(),
                Align::Center,
            );
        }
        if let Some((processed, total)) = self.progress {
            let left_anchor = layout
                .action
                .or(layout.details)
                .map_or(card.left + 14.0, |r| r.right + 8.0);
            let count_rect = Rect::new(
                left_anchor,
                card.bottom - 38.0,
                card.right - 14.0,
                card.bottom - 14.0,
            );
            if count_rect.width() >= 48.0 {
                list.text_aligned(
                    count_rect,
                    text::ellipsize(
                        &format!("{processed} / {total}"),
                        TextStyle::Caption,
                        count_rect.width(),
                    ),
                    TextStyle::Caption,
                    p.muted,
                    Align::Trailing,
                );
            }
            let track = Rect::new(
                card.left + 14.0,
                card.bottom - 9.0,
                card.right - 14.0,
                card.bottom - 6.0,
            );
            let fraction = if total == 0 {
                1.0
            } else {
                processed as f32 / total as f32
            }
            .clamp(0.0, 1.0);
            list.rounded_rect_alpha(track, 2.0, p.foreground, 0.10);
            if fraction > 0.0 {
                list.rounded_rect(
                    Rect::new(
                        track.left,
                        track.top,
                        track.left + track.width() * fraction,
                        track.bottom,
                    ),
                    2.0,
                    if self.error { p.danger } else { p.accent },
                );
            }
        }
        list.pop_clip();
    }
}

struct Preview {
    lines: Vec<String>,
    truncated: bool,
}

fn preview_height(preview: &Preview, line_height: f32, progress: bool, has_action: bool) -> f32 {
    (preview.lines.len().max(1) as f32 * line_height + 24.0).max(48.0)
        + if preview.truncated || progress || has_action {
            28.0
        } else {
            0.0
        }
        + if progress { 6.0 } else { 0.0 }
}

fn preview_source(message: &str) -> (&str, bool) {
    // 仅限制预览的成形工作量；错误日志等完整长消息仍由详情窗口读取原字段。
    let message = message.trim();
    let preview = mochi_core::text_util::truncate_chars(message, 1024);
    (preview, preview.len() < message.len())
}

fn preview_lines(message: &str, width: f32, max_lines: usize) -> Preview {
    let (source, mut truncated) = preview_source(message);
    let mut lines = Vec::new();
    'preview: for line in source.lines() {
        for runs in text::wrap_source(line, TextStyle::Label, width) {
            lines.push(runs.iter().map(|run| run.text.as_str()).collect::<String>());
            if lines.len() > max_lines {
                lines.truncate(max_lines);
                truncated = true;
                break 'preview;
            }
        }
    }
    if truncated {
        if let Some(last) = lines.last_mut() {
            *last = last.trim_end().to_owned() + "…";
        }
    }
    let lines = lines
        .into_iter()
        .map(|line| {
            let shown = text::ellipsize(&line, TextStyle::Label, width);
            truncated |= shown != line;
            shown
        })
        .collect();
    Preview { lines, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{draw::DrawCmd, theme};

    fn notice(message: &str) -> Toast {
        Toast {
            message: message.into(),
            expires: 200,
            error: false,
            progress: None,
            action: None,
        }
    }

    #[test]
    fn short_notices_fit_the_message_and_only_truncated_notices_offer_details() {
        let area = Rect::new(12.0, 8.0, 812.0, 608.0);
        let short_layout = notice("已保存").layout(area, 100);
        let long_layout = notice(&"很长的消息".repeat(50)).layout(area, 100);
        let short = short_layout.card.unwrap();
        let long = long_layout.card.unwrap();
        assert!(short.width() < long.width());
        assert!(short.height() < long.height());
        assert_eq!(short.height(), 48.0);
        assert!(short_layout.details.is_none());
        assert!(long_layout.details.is_some());
        assert_eq!(long.width(), CARD_WIDTH);
        assert_eq!(short.right, area.right - MARGIN);
        assert_eq!(short.top, area.top + MARGIN);

        let two_lines = notice("第一行\n第二行").layout(area, 100);
        assert!(two_lines.details.is_none());
        assert_eq!(two_lines.card.unwrap().height(), 68.0);
    }

    #[test]
    fn preview_ellipsizes_the_last_visible_line_without_changing_the_message() {
        let message = "当前按名称排序\n切换为手动排序后，可拖拽调整顺序\n".repeat(20);
        let toast = notice(&message);
        let preview = preview_lines(&toast.message, CARD_WIDTH - 32.0, 2);
        assert!(preview.truncated);
        assert_eq!(preview.lines.len(), 2);
        assert!(preview.lines.last().unwrap().ends_with('…'));
        assert!(preview.lines.iter().all(|line| !line.contains('\n')));
        assert_eq!(toast.message, message);
    }

    #[test]
    fn ordinary_notices_paint_only_their_message_without_a_generic_title() {
        let mut list = DrawList::new();
        notice("已保存").paint(
            &mut list,
            Rect::new(0.0, 0.0, 800.0, 600.0),
            100,
            theme::tokens().palette(false),
        );
        let labels: Vec<_> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["已保存"]);
    }

    #[test]
    fn toast_error_tone_is_independent_of_language_or_user_text() {
        let palette = theme::tokens().palette(false);
        let area = Rect::new(0.0, 0.0, 800.0, 600.0);
        for (message, error) in [("Could not save file", true), ("文档：失败经验总结", false)]
        {
            let mut list = DrawList::new();
            let mut toast = notice(message);
            toast.error = error;
            toast.paint(&mut list, area, 0, palette);
            let expected = if error {
                Icon::ALERT_CIRCLE
            } else {
                Icon::INFO
            };
            let expected_color = if error { palette.danger } else { palette.muted };
            assert!(list
                .cmds()
                .iter()
                .any(|cmd| matches!(cmd, DrawCmd::Icon { icon, color, .. } if *icon == expected && *color == expected_color)));
            assert!(list.finish().is_ok());
        }
    }

    #[test]
    fn routine_progress_preserves_the_count_and_track_without_details() {
        let mut list = DrawList::new();
        let toast = Toast::progress("正在建立搜索索引", 12, 48);
        let area = Rect::new(0.0, 0.0, 800.0, 600.0);
        let layout = toast.layout(area, 100);
        let card = layout.card.unwrap();
        toast.paint(&mut list, area, 100, theme::tokens().palette(false));
        assert!(layout.details.is_none());
        assert!(card.height() < 100.0);
        assert!(list
            .cmds()
            .iter()
            .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "12 / 48")));
        assert!(list.cmds().iter().any(|cmd| matches!(cmd, DrawCmd::RoundedRect { rect, .. } if (rect.width() - (card.width() - 28.0) * 0.25).abs() < 0.1 && rect.height() == 3.0)));
        assert!(list.finish().is_ok());
    }

    #[test]
    fn narrow_cards_and_hit_targets_stay_inside_the_viewport() {
        let toast = notice(&"完整的长通知内容".repeat(40));
        let area = Rect::new(20.0, 30.0, 244.0, 170.0);
        let layout = toast.layout(area, 100);
        let card = layout.card.unwrap();
        assert!(card.left >= area.left + MARGIN && card.bottom <= area.bottom - MARGIN);
        for (rect, expected) in [
            (layout.details.unwrap(), Hit::Details),
            (layout.close.unwrap(), Hit::Close),
        ] {
            assert_eq!(card.intersect(&rect), rect);
            assert_eq!(
                toast.hit(area, 100, rect.left + 1.0, rect.top + 1.0),
                Some(expected)
            );
        }
        assert_eq!(layout.hit(card.left + 1.0, card.top + 1.0), Some(Hit::Body));
        assert_eq!(layout.hit(card.right + 1.0, card.top + 1.0), None);
        let mut list = DrawList::new();
        toast.paint(&mut list, area, 100, theme::tokens().palette(false));
        assert!(list.finish().is_ok());
    }

    #[test]
    fn action_pill_lays_out_without_overlapping_details_or_close_and_hits_action() {
        let area = Rect::new(0.0, 0.0, 900.0, 640.0);
        for msg in [
            "已导出到：D:/exports/报告.pdf",
            &"很长的导出路径：".repeat(30),
        ] {
            let mut toast = notice(msg);
            toast.action = Some((
                "打开所在文件夹".into(),
                ToastAction::RevealInExplorer(PathBuf::from("D:/exports/报告.pdf")),
            ));
            let layout = toast.layout(area, 100);
            let card = layout.card.unwrap();
            let action = layout.action.unwrap();
            let close = layout.close.unwrap();
            assert_eq!(card.intersect(&action), action);
            assert!(action.intersect(&close).is_empty());
            if let Some(details) = layout.details {
                assert!(action.intersect(&details).is_empty());
            }
            assert_eq!(
                toast.hit(
                    area,
                    100,
                    (action.left + action.right) * 0.5,
                    (action.top + action.bottom) * 0.5,
                ),
                Some(Hit::Action)
            );
            let mut list = DrawList::new();
            toast.paint(&mut list, area, 100, theme::tokens().palette(false));
            assert!(list.cmds().iter().any(
                |cmd| matches!(cmd, DrawCmd::Text { text, .. } if text.contains("打开所在文件夹"))
            ));
            assert!(list.finish().is_ok());
        }
    }

    #[test]
    fn expired_notices_have_no_paint_or_hit_targets() {
        let toast = notice("已保存");
        let area = Rect::new(0.0, 0.0, 800.0, 600.0);
        let mut list = DrawList::new();
        toast.paint(&mut list, area, 200, theme::tokens().palette(false));
        assert!(list.cmds().is_empty());
        assert!(toast.layout(area, 200).card.is_none());
    }
}
