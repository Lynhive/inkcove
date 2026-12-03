//! 绘制导入来源选择界面。
use super::*;
use crate::ui::draw::{Align, TextStyle};
use crate::ui::interaction::ScrollState;

impl State {
    pub fn paint(&self, list: &mut DrawList, viewport: Rect, p: &Palette) {
        let layout = self.layout(viewport);
        let panel = layout.panel;
        let title_extra = large_title_extra();
        list.modal_overlay(viewport, p);
        list.dialog_surface(panel, p);
        let title_top = panel.top + if layout.compact { 8.0 } else { 20.0 };
        let title_bottom = panel.top + if layout.compact { 32.0 } else { 48.0 } + title_extra;
        list.text(
            Rect::new(
                panel.left + 24.0,
                title_top,
                layout.close.left - 8.0,
                title_bottom,
            ),
            mochi_i18n::text("surfaces.import.title"),
            TextStyle::Large,
            p.foreground,
        );
        list.text(
            Rect::new(
                panel.left + 24.0,
                panel.top + if layout.compact { 34.0 } else { 54.0 } + title_extra,
                panel.right - 24.0,
                panel.top + if layout.compact { 50.0 } else { 78.0 } + title_extra,
            ),
            text::ellipsize(&self.summary, TextStyle::Small, panel.width() - 48.0),
            TextStyle::Small,
            p.muted,
        );
        list.text(
            Rect::new(
                panel.left + 24.0,
                panel.top + if layout.compact { 54.0 } else { 86.0 } + title_extra,
                panel.right - 24.0,
                panel.top + if layout.compact { 70.0 } else { 108.0 } + title_extra,
            ),
            mochi_i18n::text("surfaces.import.destination"),
            TextStyle::Label,
            p.foreground,
        );
        list.icon_centered(layout.close, Icon::X, 16.0, p.muted);
        list.rounded_border(layout.tree, 6.0, p.border);
        list.push_clip(layout.tree);
        for (index, folder) in self.folders.iter().enumerate() {
            let row = self.row_rect(&layout, index);
            if row.bottom <= layout.tree.top || row.top >= layout.tree.bottom {
                continue;
            }
            let selected = Some(&folder.path) == self.selected.as_ref();
            if selected {
                list.rounded_rect(row, 4.0, p.selection_background_on(p.surface));
            } else if matches!(self.hover, Some(Hit::Select(i) | Hit::Toggle(i)) if i == index) {
                list.hover_fill(row, 4.0, p);
            }
            if selected && self.focus == Focus::Tree {
                list.rounded_border(row, 4.0, p.focus_ring());
            }
            let toggle = self.toggle_rect(&layout, index);
            if folder.expandable {
                list.icon_centered(
                    toggle,
                    if folder.expanded {
                        Icon::CHEVRON_DOWN
                    } else {
                        Icon::CHEVRON_RIGHT
                    },
                    14.0,
                    p.muted,
                );
            }
            let icon = Rect::from_size(toggle.right + 2.0, row.top + 7.0, 18.0, 18.0);
            list.icon_centered(
                icon,
                if folder.expanded {
                    Icon::FOLDER_OPEN
                } else {
                    Icon::FOLDER
                },
                17.0,
                if selected { p.accent_text() } else { p.muted },
            );
            let text_left = (icon.right + 8.0).min(row.right - 30.0);
            let text_rect = Rect::new(
                text_left,
                row.top + 3.0,
                (row.right - 30.0).max(text_left),
                row.bottom - 3.0,
            );
            list.text(
                text_rect,
                text::ellipsize(&folder.name, TextStyle::Label, text_rect.width().max(0.0)),
                TextStyle::Label,
                p.foreground,
            );
            if selected {
                list.icon_centered(
                    Rect::from_size(row.right - 26.0, row.top + 7.0, 18.0, 18.0),
                    Icon::CHECK,
                    16.0,
                    p.accent_text(),
                );
            }
        }
        if self.folders.is_empty() {
            list.text(
                Rect::new(
                    layout.tree.left + 16.0,
                    layout.tree.top + 12.0,
                    layout.tree.right - 16.0,
                    layout.tree.top + 42.0,
                ),
                text::ellipsize(
                    mochi_i18n::text("surfaces.import.no_library"),
                    TextStyle::Small,
                    layout.tree.width() - 32.0,
                ),
                TextStyle::Small,
                p.muted,
            );
        }
        list.pop_clip();
        if layout.max_scroll > 0.0 {
            let height = (layout.tree.height().powi(2)
                / (layout.tree.height() + layout.max_scroll))
                .max(24.0)
                .min(layout.tree.height());
            let top = layout.tree.top
                + (layout.tree.height() - height)
                    * ScrollState::from_max(layout.max_scroll).clamp(self.scroll)
                    / layout.max_scroll;
            list.rounded_rect(
                Rect::from_size(layout.tree.right + 6.0, top, 3.0, height),
                1.5,
                p.muted,
            );
        }
        let target = self.destination_label();
        let destination_rect = if layout.compact {
            Rect::new(
                panel.left + 24.0,
                panel.bottom - 76.0,
                panel.right - 24.0,
                panel.bottom - 54.0,
            )
        } else {
            Rect::new(
                panel.left + 24.0,
                panel.bottom - 138.0,
                panel.right - 24.0,
                panel.bottom - 114.0,
            )
        };
        list.text(
            destination_rect,
            text::ellipsize(
                &mochi_i18n::message("surfaces.import.target", &[("target", target.to_string())]),
                TextStyle::Small,
                panel.width() - 48.0,
            ),
            TextStyle::Small,
            p.foreground,
        );
        let footer_hint = if self.error.is_empty() {
            mochi_i18n::text("surfaces.import.source_hint")
        } else {
            self.error.as_str()
        };
        if !layout.compact || !self.error.is_empty() {
            let hint_rect = if layout.compact {
                Rect::new(
                    panel.left + 24.0,
                    panel.bottom - 100.0,
                    panel.right - 24.0,
                    panel.bottom - 80.0,
                )
            } else {
                Rect::new(
                    panel.left + 24.0,
                    panel.bottom - 112.0,
                    panel.right - 24.0,
                    panel.bottom - 88.0,
                )
            };
            list.text(
                hint_rect,
                text::ellipsize(footer_hint, TextStyle::Small, panel.width() - 48.0),
                TextStyle::Small,
                if self.error.is_empty() {
                    p.muted
                } else {
                    p.danger
                },
            );
        }
        for (rect, hit, focus, label) in [
            (
                layout.cancel,
                Hit::Cancel,
                Focus::Cancel,
                mochi_i18n::text("surfaces.import.cancel"),
            ),
            (
                layout.confirm,
                Hit::Confirm,
                Focus::Confirm,
                mochi_i18n::text("surfaces.import.confirm"),
            ),
        ] {
            let primary = hit == Hit::Confirm;
            let enabled = !primary || self.selected.is_some();
            let start = list.cmds().len();
            if primary && enabled {
                list.glass_button(rect, 6.0, p, enabled && self.hover == Some(hit));
            } else {
                list.rounded_rect(rect, 6.0, p.surface_muted);
            }
            if self.focus == focus && enabled {
                list.rounded_border(rect, 6.0, p.focus_ring());
            } else if self.hover == Some(hit) && enabled {
                list.rounded_border(rect, 6.0, p.border_strong());
            }
            list.text_aligned(
                rect,
                label,
                TextStyle::Label,
                if primary && enabled {
                    p.button_foreground()
                } else if enabled {
                    p.foreground
                } else {
                    p.muted
                },
                Align::Center,
            );
            if !enabled {
                list.fade_since(start, rect, 0.45);
            }
        }
    }
}
