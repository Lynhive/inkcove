//! 定义导出对话框的状态、布局和操作命中检测。
use super::{
    draw::{DrawList, TextStyle},
    layout::Rect,
    text,
    theme::Palette,
};
use crate::ui::interaction::hit_region;
use mochi_core::exports::enrichment::{ConversationMode, Options};
use std::path::PathBuf;
#[derive(Debug, Clone)]
pub struct State {
    pub source: PathBuf,
    pub options: Options,
    pub focus: usize,
    pub hover: Option<usize>,
    pub card_theme: usize,
    pub custom_output: Option<PathBuf>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Cancel,
    Submit,
}

/// The title-bar close button has its own hover target, separate from Cancel.
pub const CLOSE_HIT: usize = 9;

fn large_title_extra() -> f32 {
    (TextStyle::Large.line_height() - 28.0).max(0.0)
}

fn chip_label(index: usize) -> &'static str {
    match index {
        0 => "PDF",
        1 => "HTML",
        2 => "Markdown",
        10 => mochi_i18n::text("surfaces.export.share_card"),
        11 => mochi_i18n::text("surfaces.export.theme.paper"),
        12 => mochi_i18n::text("surfaces.export.theme.ink"),
        13 => mochi_i18n::text("surfaces.export.theme.glass"),
        14 => mochi_i18n::text("surfaces.export.theme.pine"),
        _ => unreachable!("export chip index"),
    }
}

fn chip_row(left: f32, right: f32, top: f32, indices: [usize; 4]) -> Vec<(usize, Rect)> {
    let available = (right - left - 18.0).max(0.0);
    let widths = indices.map(|index| text::measure(chip_label(index), TextStyle::Label) + 30.0);
    let total: f32 = widths.iter().sum();
    let extra = ((available - total) / 4.0).max(0.0);
    let scale = (available / total).min(1.0);
    let mut x = left;
    indices
        .into_iter()
        .zip(widths)
        .map(|(index, width)| {
            let width = width * scale + extra;
            let rect = Rect::from_size(x, top, width, 36.0);
            x += width + 6.0;
            (index, rect)
        })
        .collect()
}

impl State {
    pub fn new(source: PathBuf, format: String) -> Self {
        let focus = if format == "share-card" {
            10
        } else {
            ["pdf", "html", "markdown"]
                .iter()
                .position(|s| *s == format)
                .unwrap_or(0)
        };
        Self {
            source,
            options: Options {
                format,
                ..Default::default()
            },
            focus,
            hover: None,
            card_theme: 0,
            custom_output: None,
        }
    }
    pub fn rect(&self, viewport: Rect) -> Rect {
        let w = 400.0_f32.min(viewport.width() - 24.0);
        let h = 498.0 + large_title_extra();
        Rect::from_size(
            (viewport.left + viewport.right - w) / 2.0,
            (viewport.top + viewport.bottom - h) / 2.0,
            w,
            h,
        )
    }
    pub fn parts(&self, viewport: Rect) -> Vec<(usize, Rect)> {
        let r = self.rect(viewport);
        let title_extra = large_title_extra();
        let left = r.left + 24.0;
        let right = r.right - 24.0;
        let mut out = chip_row(left, right, r.top + 88.0 + title_extra, [0, 1, 2, 10]);
        if self.options.format == "share-card" {
            out.extend(chip_row(
                left,
                right,
                r.top + 146.0 + title_extra,
                [11, 12, 13, 14],
            ));
        } else if self.options.format != "markdown" {
            out.push((
                3,
                Rect::new(
                    left,
                    r.top + 138.0 + title_extra,
                    right,
                    r.top + 194.0 + title_extra,
                ),
            ));
        }
        for i in 0..3 {
            out.push((
                4 + i,
                Rect::new(
                    left,
                    r.top + 228.0 + title_extra + i as f32 * 62.0,
                    right,
                    r.top + 284.0 + title_extra + i as f32 * 62.0,
                ),
            ));
        }
        out.push((
            7,
            Rect::new(
                right - 168.0,
                r.bottom - 60.0,
                right - 88.0,
                r.bottom - 24.0,
            ),
        ));
        out.push((
            8,
            Rect::new(right - 80.0, r.bottom - 60.0, right, r.bottom - 24.0),
        ));
        out
    }
    pub fn hit(&self, viewport: Rect, x: f32, y: f32) -> Option<usize> {
        if !self.rect(viewport).contains(x, y) {
            return Some(7);
        }
        let r = self.rect(viewport);
        if Rect::from_size(r.right - 40.0, r.top + 16.0, 24.0, 24.0).contains(x, y) {
            return Some(CLOSE_HIT);
        }
        hit_region(self.parts(viewport), x, y, |(_, rect)| *rect).map(|(i, _)| i)
    }

    pub fn feedback_rect(&self, viewport: Rect, x: f32, y: f32) -> Option<Rect> {
        let panel = self.rect(viewport);
        if !panel.contains(x, y) {
            return None;
        }
        let hit = self.hit(viewport, x, y)?;
        if hit == CLOSE_HIT {
            return Some(Rect::from_size(
                panel.right - 40.0,
                panel.top + 16.0,
                24.0,
                24.0,
            ));
        }
        self.parts(viewport)
            .into_iter()
            .find(|(index, _)| *index == hit)
            .map(|(_, rect)| rect)
    }
    pub fn activate(&mut self, index: usize) -> Option<Action> {
        if index == CLOSE_HIT {
            return Some(Action::Cancel);
        }
        self.focus = index;
        match index {
            0..=2 => {
                self.options.format = ["pdf", "html", "markdown"][index].into();
            }
            10 => {
                self.options.format = "share-card".into();
            }
            11..=14 => {
                self.card_theme = index - 11;
            }
            3 if self.options.format != "markdown" => {
                self.options.comments = !self.options.comments;
            }
            4..=6 => {
                self.options.conversation = [
                    ConversationMode::None,
                    ConversationMode::Answer,
                    ConversationMode::QuestionAnswer,
                ][index - 4]
            }
            7 => return Some(Action::Cancel),
            8 => return Some(Action::Submit),
            _ => {}
        }
        None
    }
    pub fn key(&mut self, key: u16, shift: bool) -> Option<Action> {
        match key {
            0x1b => Some(Action::Cancel),
            0x0d => Some(Action::Submit),
            0x20 => self.activate(self.focus),
            0x09 => {
                loop {
                    self.focus = if shift {
                        (self.focus + 8) % 9
                    } else {
                        (self.focus + 1) % 9
                    };
                    if self.focus != 3 || self.options.format != "markdown" {
                        break;
                    }
                }
                None
            }
            _ => None,
        }
    }
    pub fn paint(&self, list: &mut DrawList, viewport: Rect, p: &Palette) {
        let r = self.rect(viewport);
        let title_extra = large_title_extra();
        list.modal_overlay(viewport, p);
        list.dialog_surface(r, p);
        let close = Rect::from_size(r.right - 40.0, r.top + 16.0, 24.0, 24.0);
        let close_hover = self.hover == Some(CLOSE_HIT);
        if close_hover {
            list.hover_fill(close, 5.0, p);
        }
        list.icon_centered(
            close,
            super::icons::Icon::X,
            16.0,
            if close_hover { p.foreground } else { p.muted },
        );
        let left = r.left + 24.0;
        let right = r.right - 24.0;
        list.text(
            Rect::new(left, r.top + 20.0, right, r.top + 48.0 + title_extra),
            mochi_i18n::text("surfaces.export.title"),
            TextStyle::Large,
            p.foreground,
        );
        let name = self
            .source
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        list.text(
            Rect::new(
                left,
                r.top + 51.0 + title_extra,
                right,
                r.top + 75.0 + title_extra,
            ),
            text::ellipsize(&name, TextStyle::Label, right - left),
            TextStyle::Label,
            p.muted,
        );
        list.text(
            Rect::new(
                left,
                r.top + 201.0 + title_extra,
                right,
                r.top + 226.0 + title_extra,
            ),
            mochi_i18n::text("surfaces.export.ai_anchor"),
            TextStyle::Label,
            p.foreground,
        );
        if self.options.format == "markdown" {
            list.text(
                Rect::new(
                    left,
                    r.top + 143.0 + title_extra,
                    right,
                    r.top + 190.0 + title_extra,
                ),
                mochi_i18n::text("surfaces.export.markdown_hint"),
                TextStyle::Caption,
                p.muted,
            );
        }
        for (index, box_) in self.parts(viewport) {
            let selected = match index {
                0..=2 => self.options.format == ["pdf", "html", "markdown"][index],
                10 => self.options.format == "share-card",
                11..=14 => self.card_theme == index - 11,
                3 => self.options.comments,
                4 => self.options.conversation == ConversationMode::None,
                5 => self.options.conversation == ConversationMode::Answer,
                6 => self.options.conversation == ConversationMode::QuestionAnswer,
                _ => false,
            };
            let fill = if index == 8 {
                p.accent
            } else if self.hover == Some(index) {
                p.surface_muted
            } else {
                p.surface
            };
            if index == 8 {
                list.glass_button(box_, 5.0, p, self.hover == Some(index));
            } else {
                list.rounded_rect(box_, 5.0, fill);
            }
            if index != 8 || self.focus == index {
                list.rounded_border(
                    box_,
                    5.0,
                    if selected || self.focus == index {
                        p.accent
                    } else {
                        p.border
                    },
                );
            }
            let label = match index {
                0..=2 | 10..=14 => chip_label(index),
                3 => mochi_i18n::text("surfaces.export.comments"),
                4 => mochi_i18n::text("surfaces.export.no_ai"),
                5 => mochi_i18n::text("surfaces.export.answer_only"),
                6 => mochi_i18n::text("surfaces.export.question_answer"),
                7 => mochi_i18n::text("surfaces.export.cancel"),
                _ => mochi_i18n::text("surfaces.export.title"),
            };
            let is_chip = matches!(index, 0..=2 | 10..=14);
            let has_indicator = index < 7 || matches!(index, 10..=14);
            let inset = if is_chip {
                22.0
            } else if index < 7 {
                30.0
            } else {
                16.0
            };
            if has_indicator {
                let circle_x = if is_chip {
                    box_.left + 6.0
                } else {
                    box_.left + 10.0
                };
                let circle = Rect::from_size(circle_x, box_.top + 12.0, 12.0, 12.0);
                list.rounded_border(circle, if index == 3 { 2.0 } else { 6.0 }, p.border);
                if selected {
                    if index == 3 {
                        list.icon_centered(circle, super::icons::Icon::CHECK, 12.0, p.accent);
                    } else {
                        list.rounded_rect(
                            Rect::from_size(circle.left + 3.0, circle.top + 3.0, 6.0, 6.0),
                            3.0,
                            p.accent,
                        );
                    }
                }
            }
            list.text(
                Rect::new(
                    box_.left + inset,
                    box_.top,
                    box_.right - 8.0,
                    box_.top + 36.0,
                ),
                text::ellipsize(
                    label,
                    TextStyle::Label,
                    (box_.width() - inset - 8.0).max(0.0),
                ),
                TextStyle::Label,
                if index == 8 {
                    p.button_foreground()
                } else {
                    p.foreground
                },
            );
            let detail = match index {
                3 => mochi_i18n::text("surfaces.export.comments_hint"),
                4 => mochi_i18n::text("surfaces.export.no_ai_hint"),
                5 => mochi_i18n::text("surfaces.export.answer_hint"),
                6 => mochi_i18n::text("surfaces.export.question_hint"),
                _ => "",
            };
            if !detail.is_empty() {
                list.text(
                    Rect::new(
                        box_.left + inset,
                        box_.top + 31.0,
                        box_.right - 8.0,
                        box_.bottom - 3.0,
                    ),
                    detail,
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }
        let footer_hint_w = (right - 176.0 - left).max(0.0);
        if footer_hint_w >= 48.0 {
            let path_hint = self
                .custom_output
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| mochi_i18n::text("app.export.choose_export_path").to_owned());
            list.text(
                Rect::new(left, r.bottom - 52.0, right - 176.0, r.bottom - 28.0),
                text::ellipsize(&path_hint, TextStyle::Caption, footer_hint_w),
                TextStyle::Caption,
                p.muted,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::draw::DrawCmd;
    use super::*;
    use crate::ui::theme;

    #[test]
    fn share_card_chips_fit_localized_labels_and_keep_their_hit_targets() {
        let viewport = Rect::from_size(0.0, 0.0, 800.0, 600.0);
        for (locale, labels) in [
            (
                "zh-CN",
                [
                    "PDF",
                    "HTML",
                    "Markdown",
                    "分享长图",
                    "宣纸白",
                    "砚池黑",
                    "磨砂玻璃",
                    "松烟青",
                ],
            ),
            (
                "en",
                [
                    "PDF",
                    "HTML",
                    "Markdown",
                    "Long Image",
                    "Paper",
                    "Ink",
                    "Frosted Glass",
                    "Pine",
                ],
            ),
        ] {
            mochi_i18n::with_locale(locale, || {
                let state = State::new("note.md".into(), "share-card".into());
                let panel = state.rect(viewport);
                for (index, rect) in state.parts(viewport) {
                    if !matches!(index, 0..=2 | 10..=14) {
                        continue;
                    }
                    assert!(rect.left >= panel.left && rect.right <= panel.right);
                    assert!(rect.top >= panel.top && rect.bottom <= panel.bottom);
                    assert_eq!(
                        state.hit(
                            viewport,
                            (rect.left + rect.right) / 2.0,
                            (rect.top + rect.bottom) / 2.0
                        ),
                        Some(index)
                    );
                }
                let mut list = DrawList::new();
                state.paint(&mut list, viewport, theme::tokens().palette(false));
                for label in labels {
                    let (rect, style) = list
                        .cmds()
                        .iter()
                        .find_map(|cmd| match cmd {
                            DrawCmd::Text {
                                rect, text, style, ..
                            } if text == label => Some((*rect, *style)),
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {locale} chip label: {label}"));
                    assert!(text::measure(label, style) <= rect.width() + 0.5);
                }
                assert!(list.finish().is_ok());
            });
        }
    }

    #[test]
    fn choices_keyboard_and_geometry_stay_inside_the_dialog() {
        let mut state = State::new("笔记.md".into(), "pdf".into());
        assert_eq!(state.options.conversation, ConversationMode::None);
        assert!(!state.options.comments);
        state.activate(3);
        state.activate(6);
        assert!(state.options.comments);
        assert_eq!(state.options.conversation, ConversationMode::QuestionAnswer);
        state.activate(2);
        assert!(state.options.comments); // Markdown 格式下隐藏；切回其他格式时恢复。
        assert!(!state
            .parts(Rect::from_size(0.0, 0.0, 1200.0, 800.0))
            .iter()
            .any(|(i, _)| *i == 3));
        state.key(9, false);
        assert_eq!(state.focus, 4);
        for viewport in [
            Rect::from_size(0.0, 0.0, 1200.0, 800.0),
            Rect::from_size(0.0, 0.0, 800.0, 600.0),
        ] {
            let r = state.rect(viewport);
            assert!(r.top >= viewport.top && r.bottom <= viewport.bottom);
            for (i, b) in state.parts(viewport) {
                assert!(
                    b.left >= r.left
                        && b.right <= r.right
                        && b.top >= r.top
                        && b.bottom <= r.bottom
                );
                assert_eq!(
                    state.hit(viewport, (b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0),
                    Some(i)
                );
            }
        }
        assert_eq!(state.key(27, false), Some(Action::Cancel));
        assert_eq!(state.key(13, false), Some(Action::Submit));
    }
}
