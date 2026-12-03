//! 桌面卡片控制台两种视图模式下图标按钮的工具提示文案与锚点。
use super::super::Field;
use super::{Hit, Layout, State};
use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    layout::Rect,
    text,
    theme::Palette,
};

fn same_command(a: Hit, b: Hit) -> bool {
    a == b
        || matches!(
            (a, b),
            (Hit::OpacityTrack(_), Hit::OpacityTrack(_))
                | (Hit::FontSizeTrack(_), Hit::FontSizeTrack(_))
                | (Hit::CornerRadiusTrack(_), Hit::CornerRadiusTrack(_))
                | (Hit::EditPreference(Field::CardName), Hit::CardName)
                | (Hit::EditPreference(Field::PageName), Hit::PageName)
        )
}

pub(super) fn paint(list: &mut DrawList, state: &State, layout: &Layout, p: &Palette) {
    let Some(hit) = state.tooltip_hit() else {
        return;
    };
    let Some(label) = label(state, hit) else {
        return;
    };
    if label.is_empty() {
        return;
    }
    let candidates: Vec<_> = layout
        .controls
        .iter()
        .filter(|(rect, candidate)| {
            same_command(*candidate, hit)
                && layout.control_visible(
                    *candidate,
                    (rect.left + rect.right) / 2.0,
                    (rect.top + rect.bottom) / 2.0,
                )
        })
        .collect();
    let rect = state
        .hover_rect
        .filter(|_| !state.tooltip.keyboard && state.hover == Some(hit))
        .filter(|r| layout.control_visible(hit, (r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0))
        .or_else(|| {
            candidates
                .iter()
                .copied()
                .find(|(rect, _)| match hit {
                    Hit::CardVisible(i) | Hit::CardLock(i) => {
                        if state.hovered_card == Some(i) {
                            layout.cards_body.contains(rect.left + 1.0, rect.top + 1.0)
                        } else {
                            layout.right_body.contains(rect.left + 1.0, rect.top + 1.0)
                        }
                    }
                    _ => true,
                })
                .or_else(|| candidates.first().copied())
                .map(|(rect, _)| *rect)
        });
    let Some(rect) = rect else { return };
    let available = (layout.frame.width() - 16.0).max(1.0);
    let width = (text::measure(&label, TextStyle::Caption) + 24.0).min(available);
    let left = rect
        .left
        .min(layout.frame.right - width - 8.0)
        .max(layout.frame.left + 8.0);
    let height = 30.0;
    let top = if rect.bottom + height + 8.0 <= layout.frame.bottom {
        rect.bottom + 6.0
    } else {
        (rect.top - height - 6.0).max(layout.frame.top + 8.0)
    };
    let tip = Rect::from_size(left, top, width, height);
    list.rounded_rect_alpha(
        Rect::new(
            tip.left - 2.0,
            tip.top + 2.0,
            tip.right + 2.0,
            tip.bottom + 4.0,
        ),
        7.0,
        0x000000,
        0.10,
    );
    list.rounded_rect(tip, 6.0, p.surface);
    list.rounded_border(tip, 6.0, p.border);
    list.text_aligned(
        Rect::new(tip.left + 8.0, tip.top, tip.right - 8.0, tip.bottom),
        text::ellipsize(&label, TextStyle::Caption, width - 16.0),
        TextStyle::Caption,
        p.foreground,
        Align::Center,
    );
}

fn label(state: &State, hit: Hit) -> Option<String> {
    let key = match hit {
        Hit::Close => "close",
        Hit::NewCard => "new_card",
        Hit::Import => "import",
        Hit::ExportAll => "export_all",
        Hit::HideAll => "hide_all",
        Hit::Card(i) => return state.config.cards.get(i).map(|card| card.title.clone()),
        Hit::CardDelete(_) => "delete_card",
        Hit::CardUp(_) => "card_up",
        Hit::CardDown(_) => "card_down",
        Hit::CardExport(_) => "export_card",
        Hit::CardLocate(_) => "locate_card",
        Hit::CardDuplicate(_) => "duplicate_card",
        Hit::CardVisible(i) => {
            if state.config.cards.get(i).is_some_and(|card| card.enabled) {
                "hide_card"
            } else {
                "show_card"
            }
        }
        Hit::CardLock(i) => {
            if state.config.cards.get(i).is_some_and(|card| card.locked) {
                "unlock_card"
            } else {
                "lock_card"
            }
        }
        Hit::CardSize(_) => "size_preset",
        Hit::DesktopMode(0) => "mode_desktop",
        Hit::DesktopMode(1) => "mode_pinned",
        Hit::DesktopMode(_) => "mode_dock",
        Hit::DockEdge(_) => "dock_edge",
        Hit::DockAlign(_) => "dock_align",
        Hit::QuickPlace(_) => "quick_place",
        Hit::LocateSelected => {
            if state
                .selected_card_ref()
                .is_some_and(|card| card.appearance.edge_dock)
            {
                "locate_dock"
            } else {
                "locate_card"
            }
        }
        Hit::PreviewMap => "screen_map",
        Hit::ToggleModuleSwitcher => "toggle_module_switcher",
        Hit::PageModule(module) => return Some(module.description().to_owned()),
        Hit::CardName => "card_name",
        Hit::Opacity(delta) => {
            if delta < 0 {
                "opacity_down"
            } else {
                "opacity_up"
            }
        }
        Hit::OpacityTrack(_) => "opacity_track",
        Hit::FontSize(delta) => {
            if delta < 0 {
                "font_down"
            } else {
                "font_up"
            }
        }
        Hit::FontSizeTrack(_) => "font_track",
        Hit::CornerRadius(delta) => {
            if delta < 0 {
                "corner_radius_decrease"
            } else {
                "corner_radius_increase"
            }
        }
        Hit::CornerRadiusTrack(_) => "corner_radius_track",
        Hit::FontColor(color) | Hit::BackgroundColor(color) => {
            let bg = matches!(hit, Hit::BackgroundColor(_));
            return Some(match color {
                None => {
                    mochi_i18n::text("ui.desktop_cards.console.tooltip.follow_theme").to_owned()
                }
                Some(mochi_core::desktop_cards::GLASS_BACKGROUND) if bg => {
                    mochi_i18n::text("ui.desktop_cards.console.tooltip.glass").to_owned()
                }
                Some(color) => mochi_i18n::message(
                    if bg {
                        "ui.desktop_cards.console.tooltip.background_swatch"
                    } else {
                        "ui.desktop_cards.console.tooltip.font_swatch"
                    },
                    &[("color", format!("#{color:06X}"))],
                ),
            });
        }
        Hit::FontCustom => "custom_font_color",
        Hit::BackgroundCustom => "custom_background",
        Hit::EditorTab(0) => "appearance",
        Hit::EditorTab(1) => "pages",
        Hit::EditorTab(_) => "studio",
        Hit::Studio(command) => {
            return super::super::studio::command_tooltip(command).map(str::to_owned)
        }
        Hit::Spacing(_) => "spacing",
        Hit::ToggleDetails => "details",
        Hit::ToggleBorder => "border",
        Hit::ToggleSeparators => "separators",
        Hit::ToggleSidebar => "sidebar",
        Hit::Page(i) => {
            return state
                .selected_card_ref()?
                .pages
                .get(i)
                .map(|page| page.title.clone())
        }
        Hit::AddPage => "add_page",
        Hit::PageDelete(_) => "delete_page",
        Hit::PageUp(_) => "page_up",
        Hit::PageDown(_) => "page_down",
        Hit::PageName => "page_name",
        Hit::PageScroll(delta) => {
            if delta < 0 {
                "pages_left"
            } else {
                "pages_right"
            }
        }
        Hit::Module(module) => return Some(module.description().to_owned()),
        Hit::ShortcutSelect(_) => "select_shortcut",
        Hit::ShortcutDelete => "delete_shortcut",
        Hit::ShortcutMove(delta) => {
            if delta < 0 {
                "shortcut_up"
            } else {
                "shortcut_down"
            }
        }
        Hit::FolderChoose => "choose_folder",
        Hit::FolderSort => "folder_sort",
        Hit::FolderToggleHidden => "hidden_files",
        Hit::ItemColor(bg, _) => {
            if bg {
                "custom_background"
            } else {
                "custom_font_color"
            }
        }
        Hit::ResetItemColor(bg, _) => {
            if bg {
                "reset_background"
            } else {
                "reset_font"
            }
        }
        Hit::LimitDown => "limit_down",
        Hit::LimitUp => "limit_up",
        Hit::LimitAll => "limit_all",
        Hit::Source => "source",
        Hit::ClearSources => "clear_sources",
        Hit::AddGroup => "add_group",
        Hit::RemoveGroup(_) => "remove_group",
        Hit::Save => "apply_close",
        Hit::SaveKeepOpen => "save",
        Hit::Cancel => "discard",
        Hit::ConfirmDelete => "confirm_delete",
        Hit::CancelDelete => "keep",
        Hit::ConfirmCancel => "confirm_discard",
        Hit::DismissCancel => "continue",
        Hit::EditPreference(field) => match field {
            Field::CardX => "position_x",
            Field::CardY => "position_y",
            Field::CardWidth => "width",
            Field::CardHeight => "height",
            Field::CardName => "card_name",
            Field::PageName => "page_name",
            Field::Limit => "limit",
            Field::ShortcutName(_) => "shortcut_name",
            Field::ShortcutTarget(_) => "shortcut_target",
            Field::FolderPath => "choose_folder",
            Field::FolderFilter => "folder_filter",
            Field::GroupName(_) => "group_name",
            Field::GroupRule(_) => "group_rule",
            Field::Utility | Field::Studio(_) => return None,
        },
        Hit::Preference(setting, delta) => {
            let label = if state.selected_page_ref().is_some() {
                super::super::preferences::value(state, setting).0
            } else {
                mochi_i18n::text("ui.desktop_cards.console.tooltip.preference")
            };
            return Some(mochi_i18n::message(
                if delta < 0 {
                    "ui.desktop_cards.console.tooltip.decrease"
                } else {
                    "ui.desktop_cards.console.tooltip.change"
                },
                &[("label", label.to_owned())],
            ));
        }
        Hit::PreferencesTab(_) | Hit::Option(_) | Hit::Route(_) | Hit::Backdrop => return None,
    };
    Some(mochi_i18n::text(&format!("ui.desktop_cards.console.tooltip.{key}")).to_owned())
}
