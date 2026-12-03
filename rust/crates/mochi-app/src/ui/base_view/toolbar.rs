//! 紧凑的多视图表格工具栏布局、绘制和提示文案。
use super::*;
use crate::ui::icons::Icon;

pub(super) const HEIGHT: f32 = 80.0;

const BUTTON: f32 = 32.0;
const GAP: f32 = 6.0;

fn add_hit(l: &mut Layout, rect: Rect, hit: Hit) {
    if !rect.is_empty() {
        l.entries.push((rect, hit));
    }
}

fn view_icon(view: &BaseView) -> Icon {
    match view.view_type {
        ViewType::Grid => Icon::TABLE,
        ViewType::Board => Icon::SQUARE_KANBAN,
        ViewType::Calendar => Icon::CALENDAR,
        ViewType::Gallery => Icon::LAYOUT_GRID,
    }
}

fn icon_for_hit(s: &State, hit: Hit) -> Option<Icon> {
    Some(match hit {
        Hit::TablesMenu => Icon::TABLE,
        Hit::ViewsMenu => Icon::LAYOUT_GRID,
        Hit::Table(_) => Icon::TABLE,
        Hit::View(i) => view_icon(s.table().views.get(i)?),
        Hit::NewTable | Hit::NewView | Hit::NewRecord => Icon::PLUS,
        Hit::NewField => Icon::COLUMNS,
        Hit::NewTemporaryDocument => Icon::FILE_PLUS2,
        Hit::MoreToolbar => Icon::MORE_HORIZONTAL,
        Hit::Filter => Icon::SLIDERS_HORIZONTAL,
        Hit::Sort => Icon::LIST_ORDERED,
        Hit::Columns => Icon::COLUMNS,
        Hit::Freeze => Icon::PIN,
        Hit::RowHeight => Icon::ROWS,
        Hit::Group => Icon::SQUARE_KANBAN,
        Hit::ExportXlsx => Icon::DOWNLOAD,
        Hit::Automations => Icon::ZAP,
        Hit::ToggleEditing if s.editing => Icon::EYE,
        Hit::ToggleEditing => Icon::PENCIL_LINE,
        Hit::ClearLocation => Icon::ARROW_LEFT,
        _ => return None,
    })
}

/// 常用的筛选、排序、分组带文字标签；启用时附上条件数量。
fn button_label(s: &State, hit: Hit) -> Option<String> {
    let (key, count) = match hit {
        Hit::Filter => ("ui.base_view.toolbar.filter", s.view().filters.len()),
        Hit::Sort => ("ui.base_view.toolbar.sort", s.view().sorts.len()),
        Hit::Group => (
            "ui.base_view.toolbar.group_plain",
            usize::from(s.view().group_by.is_some()),
        ),
        _ => return None,
    };
    let label = mochi_i18n::text(key);
    Some(if count > 0 && hit != Hit::Group {
        format!("{label} {count}")
    } else {
        label.to_owned()
    })
}

fn labeled_width(s: &State, hit: Hit) -> f32 {
    button_label(s, hit)
        .map(|label| (text::measure(&label, TextStyle::Caption) + 40.0).max(BUTTON))
        .unwrap_or(BUTTON)
}

/// 工具栏只保留常用操作；冻结、行高、添加字段等低频操作集中在「更多」菜单。
fn action_candidates(s: &State) -> Vec<(Hit, f32)> {
    let mut actions = Vec::new();
    if s.editing {
        actions.push((Hit::NewRecord, 104.0));
    }
    actions.push((Hit::Filter, labeled_width(s, Hit::Filter)));
    actions.push((Hit::Sort, labeled_width(s, Hit::Sort)));
    if s.view().view_type == ViewType::Board {
        actions.push((Hit::Group, labeled_width(s, Hit::Group)));
    }
    actions.push((Hit::Columns, BUTTON));
    if s.located.is_some() {
        actions.push((Hit::ClearLocation, BUTTON));
    }
    actions
}

/// Add toolbar and table-strip hit targets. The active view and table each have a
/// permanent menu/tab fallback; sibling tabs use whatever room remains.
pub(super) fn add_hits(l: &mut Layout, s: &State, area: Rect, table_tabs_y: f32) {
    let top = area.top + 8.0;
    let row = area.top + 44.0;
    let mut right = area.right - 12.0;
    let available = (area.width() - 24.0).max(0.0);

    // Keep the active view readable alongside a menu button. The trailing controls
    // progressively move into More on unusually narrow panes.
    let automations_enabled = crate::ui::settings_values::installed_packs()
        .supports(mochi_core::official_packs::OfficialPackId::Automations);
    let control_set: &[(Hit, f32)] = if available >= 210.0 {
        if automations_enabled {
            &[
                (Hit::ToggleEditing, BUTTON),
                (Hit::Automations, BUTTON),
                (Hit::ExportXlsx, BUTTON),
            ]
        } else {
            &[(Hit::ToggleEditing, BUTTON), (Hit::ExportXlsx, BUTTON)]
        }
    } else if available >= 198.0 && automations_enabled {
        &[(Hit::ToggleEditing, BUTTON), (Hit::Automations, BUTTON)]
    } else {
        &[(Hit::ToggleEditing, BUTTON)]
    };
    for &(hit, width) in control_set {
        add_hit(l, Rect::new(right - width, top, right, top + BUTTON), hit);
        right -= width + GAP;
    }

    let left = area.left + 12.0;
    let view_right = (right - GAP).max(left);
    let mut x = left;
    let menu_width = 32.0f32.min((view_right - x).max(0.0));
    add_hit(
        l,
        Rect::new(x, top, x + menu_width, top + BUTTON),
        Hit::ViewsMenu,
    );
    x += menu_width + GAP;

    let active = s.view_index();
    let view_widths = s
        .table()
        .views
        .iter()
        .map(|view| (text::measure(&view.name, TextStyle::Caption) + 38.0).clamp(54.0, 142.0))
        .collect::<Vec<_>>();
    let mut prefix_widths = Vec::with_capacity(view_widths.len() + 1);
    prefix_widths.push(0.0);
    for width in &view_widths {
        prefix_widths.push(prefix_widths.last().copied().unwrap_or(0.0) + width);
    }
    let slots = (view_right - x).max(0.0);
    let active_width = view_widths.get(active).copied().unwrap_or(54.0).min(slots);
    let mut window = (active, active.saturating_add(1).min(view_widths.len()));
    let mut window_score = (1usize, 0usize, 0usize, 0usize);
    // A view tab needs at least 54 px plus its inter-tab gap. Bound candidate
    // windows by what can physically fit (and cap pathological giant panes).
    let max_window_tabs = (((slots + GAP) / (54.0 + GAP)).floor() as usize).clamp(1, 32);
    let start_min = active.saturating_sub(max_window_tabs - 1);
    let end_max = active
        .saturating_add(max_window_tabs)
        .min(view_widths.len());
    for start in start_min..=active.min(view_widths.len().saturating_sub(1)) {
        for end in active.saturating_add(1)..=end_max {
            let count = end - start;
            let before = active - start;
            let after = end - active - 1;
            let natural_width =
                prefix_widths[end] - prefix_widths[start] + GAP * count.saturating_sub(1) as f32;
            let candidate_width = natural_width - view_widths[active] + active_width;
            if candidate_width > slots {
                continue;
            }
            let score = (
                count,
                before.min(after),
                usize::MAX - before.abs_diff(after),
                usize::MAX - start,
            );
            if score > window_score {
                window = (start, end);
                window_score = score;
            }
        }
    }
    for (index, &natural) in view_widths.iter().enumerate().take(window.1).skip(window.0) {
        let width = if index == active {
            active_width
        } else {
            natural
        };
        if x + width > view_right {
            break;
        }
        add_hit(
            l,
            Rect::new(x, top, x + width, top + BUTTON),
            Hit::View(index),
        );
        x += width + GAP;
    }
    if s.editing && x + BUTTON <= view_right {
        add_hit(l, Rect::new(x, top, x + BUTTON, top + BUTTON), Hit::NewView);
    }

    // More stays available at every width so controls omitted from either row
    // remain reachable without changing State based on the current viewport.
    let more = Rect::new(right.max(left), row, area.right - 12.0, row + BUTTON);
    let more = if more.width() < BUTTON {
        Rect::new(
            (area.right - 12.0 - BUTTON).max(area.left),
            row,
            area.right - 12.0,
            row + BUTTON,
        )
    } else {
        Rect::new(more.right - BUTTON, row, more.right, more.bottom)
    };
    add_hit(l, more, Hit::MoreToolbar);

    let mut x = left;
    let content_right = more.left - GAP;
    for (hit, width) in action_candidates(s) {
        if x + width > content_right {
            break;
        }
        add_hit(l, Rect::new(x, row, x + width, row + BUTTON), hit);
        x += width + GAP;
    }

    // Table tabs keep document order and the active one is highlighted in place,
    // so switching never reshuffles the strip. A compact list button reaches
    // every table when the strip overflows.
    let bottom = table_tabs_y + 3.0;
    let mut table_x = left;
    let table_right = area.right - 12.0;
    let menu_width = TABLES_MENU_WIDTH.min((table_right - table_x).max(0.0));
    add_hit(
        l,
        Rect::new(table_x, bottom, table_x + menu_width, bottom + 30.0),
        Hit::TablesMenu,
    );
    table_x += menu_width + GAP;
    let widths = s
        .document
        .tables
        .iter()
        .map(|table| (text::measure(&table.name, TextStyle::Caption) + 22.0).clamp(54.0, 156.0))
        .collect::<Vec<_>>();
    let new_table = if s.editing { BUTTON + GAP } else { 0.0 };
    let available = (table_right - table_x - new_table).max(0.0);
    let first = first_visible_table(&widths, s.table_index(), available);
    for (index, width) in widths.iter().copied().enumerate().skip(first) {
        if table_x + width > table_right - new_table {
            break;
        }
        add_hit(
            l,
            Rect::new(table_x, bottom, table_x + width, bottom + 30.0),
            Hit::Table(index),
        );
        table_x += width + GAP;
    }
    if s.editing && table_x + BUTTON <= table_right {
        add_hit(
            l,
            Rect::new(table_x, bottom, table_x + BUTTON, bottom + 30.0),
            Hit::NewTable,
        );
    }
}

const TABLES_MENU_WIDTH: f32 = 44.0;

/// First tab to lay out so the active table stays visible in a fixed-order strip.
pub(super) fn first_visible_table(widths: &[f32], active: usize, available: f32) -> usize {
    let mut first = 0;
    let span = |first: usize| -> f32 {
        widths[first..=active.min(widths.len().saturating_sub(1))]
            .iter()
            .map(|width| width + GAP)
            .sum()
    };
    while first < active && span(first) > available {
        first += 1;
    }
    first
}

/// 「更多」菜单按用途分组：视图设置、新建、数据与自动化、模式。
/// 每项带图标，与应用中其他菜单的样式一致。
pub(super) fn more_menu_items(s: &State) -> Vec<MenuItem> {
    let item = |key: &str, hit: Hit| {
        let mut item = MenuItem::new(mochi_i18n::text(key), Choice::ToolbarAction(hit));
        if let Some(icon) = icon_for_hit(s, hit) {
            item = item.icon(icon);
        }
        item
    };
    let mut groups: Vec<Vec<MenuItem>> = Vec::new();

    let mut view = vec![
        item("ui.base_view.toolbar.filter", Hit::Filter),
        item("ui.base_view.toolbar.sort", Hit::Sort),
        item("ui.base_view.toolbar.show_columns", Hit::Columns),
    ];
    if s.view().view_type == ViewType::Board {
        view.push(item("ui.base_view.toolbar.group", Hit::Group));
    }
    if s.grid() {
        view.push(item(
            "ui.base_view.toolbar.freeze_rows_columns",
            Hit::Freeze,
        ));
        view.push(item("ui.base_view.toolbar.row_height", Hit::RowHeight));
        let mut toggle_types =
            MenuItem::new("显示字段类型", Choice::ToggleFieldTypes).icon(Icon::TAG);
        toggle_types.checked = s.show_field_types;
        view.push(toggle_types);
    }
    groups.push(view);

    if s.editing {
        groups.push(vec![
            item("ui.base_view.toolbar.add_record_plain", Hit::NewRecord),
            item("ui.base_view.toolbar.add_field_plain", Hit::NewField),
            item("ui.base_view.toolbar.new_view_plain", Hit::NewView),
            item(
                "ui.base_view.toolbar.new_temporary_document",
                Hit::NewTemporaryDocument,
            ),
        ]);
    }

    let mut data = Vec::new();
    if crate::ui::settings_values::installed_packs()
        .supports(mochi_core::official_packs::OfficialPackId::Automations)
    {
        data.push(item("ui.base_view.toolbar.automations", Hit::Automations));
    }
    if !s.exporting {
        data.push(item(
            "ui.base_view.toolbar.export_view_xlsx",
            Hit::ExportXlsx,
        ));
    }
    if !data.is_empty() {
        groups.push(data);
    }

    let mut mode = vec![item(
        if s.editing {
            "ui.base_view.toolbar.switch_to_view_mode"
        } else {
            "ui.base_view.toolbar.switch_to_edit_mode"
        },
        Hit::ToggleEditing,
    )];
    if s.located.is_some() {
        mode.push(item(
            "ui.base_view.toolbar.return_to_full_view",
            Hit::ClearLocation,
        ));
    }
    groups.push(mode);

    let mut items = Vec::new();
    for group in groups {
        for (index, mut entry) in group.into_iter().enumerate() {
            if index == 0 && !items.is_empty() {
                entry = entry.separated();
            }
            items.push(entry);
        }
    }
    items
}

fn active(s: &State, hit: Hit) -> bool {
    matches!(hit, Hit::View(i) if i == s.view_index())
        || matches!(hit, Hit::Table(i) if i == s.table_index())
        || matches!(hit, Hit::Filter if !s.view().filters.is_empty())
        || matches!(hit, Hit::Sort if !s.view().sorts.is_empty())
        || matches!(hit, Hit::Columns if !s.view().hidden_field_ids.is_empty())
        || matches!(hit, Hit::Freeze if s.view().frozen_rows > 0 || s.view().frozen_columns > 0)
        || matches!(hit, Hit::Group if s.view().group_by.is_some())
        || matches!(hit, Hit::ToggleEditing if s.editing)
}

fn has_active_marker(s: &State, hit: Hit) -> bool {
    match hit {
        Hit::Filter => !s.view().filters.is_empty(),
        Hit::Sort => !s.view().sorts.is_empty(),
        Hit::Columns => !s.view().hidden_field_ids.is_empty(),
        Hit::Freeze => s.view().frozen_rows > 0 || s.view().frozen_columns > 0,
        Hit::Group => s.view().group_by.is_some(),
        _ => false,
    }
}

fn is_toolbar_hit(hit: Hit) -> bool {
    matches!(
        hit,
        Hit::TablesMenu
            | Hit::ViewsMenu
            | Hit::Table(_)
            | Hit::View(_)
            | Hit::NewTable
            | Hit::NewView
            | Hit::NewRecord
            | Hit::NewField
            | Hit::NewTemporaryDocument
            | Hit::MoreToolbar
            | Hit::Filter
            | Hit::Columns
            | Hit::Freeze
            | Hit::ExportXlsx
            | Hit::Automations
            | Hit::RowHeight
            | Hit::Sort
            | Hit::Group
            | Hit::ToggleEditing
            | Hit::ClearLocation
    )
}

fn tooltip_text(s: &State, hit: Hit) -> Option<String> {
    Some(match hit {
        Hit::TablesMenu => mochi_i18n::message(
            "ui.base_view.toolbar.tables_menu",
            &[("table", s.table().name.clone())],
        ),
        Hit::ViewsMenu => mochi_i18n::message(
            "ui.base_view.toolbar.views_menu",
            &[("view", s.view().name.clone())],
        ),
        Hit::Table(i) => mochi_i18n::message(
            "ui.base_view.toolbar.switch_table",
            &[("table", s.document.tables.get(i)?.name.clone())],
        ),
        Hit::View(i) => mochi_i18n::message(
            "ui.base_view.toolbar.switch_view",
            &[("view", s.table().views.get(i)?.name.clone())],
        ),
        Hit::NewTable => mochi_i18n::text("ui.base_view.toolbar.new_table").into(),
        Hit::NewView => mochi_i18n::text("ui.base_view.toolbar.new_view_plain").into(),
        Hit::NewRecord => mochi_i18n::text("ui.base_view.toolbar.add_record_plain").into(),
        Hit::NewField => mochi_i18n::text("ui.base_view.toolbar.add_field_plain").into(),
        Hit::NewTemporaryDocument => {
            mochi_i18n::text("ui.base_view.toolbar.new_temporary_document").into()
        }
        Hit::MoreToolbar => mochi_i18n::text("ui.base_view.toolbar.more_tools").into(),
        Hit::Filter if s.view().filters.is_empty() => {
            mochi_i18n::text("ui.base_view.toolbar.filter_records").into()
        }
        Hit::Filter => mochi_i18n::message(
            "ui.base_view.toolbar.filter_count",
            &[("count", s.view().filters.len().to_string())],
        ),
        Hit::Columns if s.view().hidden_field_ids.is_empty() => {
            mochi_i18n::text("ui.base_view.toolbar.show_hide_columns").into()
        }
        Hit::Columns => mochi_i18n::message(
            "ui.base_view.toolbar.hidden_columns",
            &[("count", s.view().hidden_field_ids.len().to_string())],
        ),
        Hit::Freeze if s.view().frozen_rows == 0 && s.view().frozen_columns == 0 => {
            mochi_i18n::text("ui.base_view.toolbar.freeze_rows_or_columns").into()
        }
        Hit::Freeze => mochi_i18n::message(
            "ui.base_view.toolbar.frozen_counts",
            &[
                ("rows", s.view().frozen_rows.to_string()),
                ("columns", s.view().frozen_columns.to_string()),
            ],
        ),
        Hit::ExportXlsx if s.exporting => {
            mochi_i18n::text("ui.base_view.toolbar.exporting_xlsx").into()
        }
        Hit::ExportXlsx => mochi_i18n::text("ui.base_view.toolbar.export_view_xlsx_plain").into(),
        Hit::Automations => mochi_i18n::text("ui.base_view.toolbar.automation_rules").into(),
        Hit::RowHeight if s.view().auto_row_height => format!(
            "行高：自适应（上限 {} px）",
            super::geometry::grid_max_row_height(s).round()
        ),
        Hit::RowHeight => mochi_i18n::message(
            "ui.base_view.toolbar.row_height_value",
            &[("pixels", grid_row_height(s).round().to_string())],
        ),
        Hit::Sort if s.view().sorts.is_empty() => {
            mochi_i18n::text("ui.base_view.toolbar.sort_records").into()
        }
        Hit::Sort => mochi_i18n::message(
            "ui.base_view.toolbar.sort_count",
            &[("count", s.view().sorts.len().to_string())],
        ),
        Hit::Group => s
            .view()
            .group_by
            .as_ref()
            .and_then(|id| s.table().fields.iter().find(|field| &field.id == id))
            .map(|field| {
                mochi_i18n::message(
                    "ui.base_view.toolbar.group_by",
                    &[("field", field.name.clone())],
                )
            })
            .unwrap_or_else(|| mochi_i18n::text("ui.base_view.toolbar.set_grouping").into()),
        Hit::ToggleEditing if s.editing => {
            mochi_i18n::text("ui.base_view.toolbar.switch_to_view_mode").into()
        }
        Hit::ToggleEditing => mochi_i18n::text("ui.base_view.toolbar.switch_to_edit_mode").into(),
        Hit::ClearLocation => mochi_i18n::text("ui.base_view.toolbar.return_to_full_view").into(),
        _ => return None,
    })
}

impl State {
    /// Return the toolbar control under the pointer and its contextual hover text.
    pub fn toolbar_tooltip(&self, area: Rect, x: f32, y: f32) -> Option<(Rect, String)> {
        if self.popup.is_some() || self.detail.is_some() {
            return None;
        }
        let l = layout(self, area);
        let hit = l.hit(x, y)?;
        if !is_toolbar_hit(hit) {
            return None;
        }
        let rect = l
            .entries
            .iter()
            .rev()
            .find(|(_, entry)| *entry == hit)
            .map(|(rect, _)| *rect)?;
        Some((rect, tooltip_text(self, hit)?))
    }
}

fn paint_button(list: &mut DrawList, s: &State, rect: Rect, hit: Hit, p: &Palette) {
    let primary = hit == Hit::NewRecord;
    let selected = active(s, hit);
    let disabled = hit == Hit::ExportXlsx && s.exporting;
    let hovered = s.hover == Some(hit);
    let pressed = s.pressed == Some(hit);
    let fill = if primary {
        Some(theme::mix(
            p.accent,
            p.background,
            if pressed { 0.2 } else { 0.12 },
        ))
    } else if disabled {
        None
    } else if pressed {
        Some(theme::mix(p.accent, p.surface_muted, 0.14))
    } else if hovered {
        Some(p.surface_muted)
    } else if selected || hit == Hit::ViewsMenu || hit == Hit::TablesMenu {
        Some(theme::mix(p.accent, p.surface_elevated, 0.07))
    } else {
        None
    };
    if let Some(fill) = fill {
        list.rounded_rect(rect, 7.0, fill);
    }

    if has_active_marker(s, hit) && (button_label(s, hit).is_none() || rect.width() <= BUTTON) {
        list.rounded_rect(
            Rect::new(
                rect.right - 8.0,
                rect.top + 5.0,
                rect.right - 3.0,
                rect.top + 10.0,
            ),
            3.0,
            p.accent,
        );
    }

    let icon = match icon_for_hit(s, hit) {
        Some(icon) => icon,
        None => return,
    };
    let icon_color = if disabled {
        p.muted
    } else if primary || selected || hit == Hit::ViewsMenu || hit == Hit::TablesMenu {
        p.accent_text()
    } else {
        p.muted
    };

    if let Some(label) = button_label(s, hit).filter(|_| rect.width() > BUTTON) {
        list.icon_centered(
            Rect::new(rect.left + 8.0, rect.top, rect.left + 26.0, rect.bottom),
            icon,
            16.0,
            icon_color,
        );
        list.text(
            Rect::new(rect.left + 30.0, rect.top, rect.right - 6.0, rect.bottom),
            text::ellipsize(&label, TextStyle::Caption, rect.width() - 36.0),
            TextStyle::Caption,
            if selected {
                p.accent_text()
            } else {
                p.foreground
            },
        );
        return;
    }

    match hit {
        Hit::NewRecord => {
            let icon_rect = Rect::new(rect.left + 10.0, rect.top, rect.left + 30.0, rect.bottom);
            list.icon_centered(icon_rect, icon, 17.0, icon_color);
            list.text(
                Rect::new(rect.left + 32.0, rect.top, rect.right - 8.0, rect.bottom),
                mochi_i18n::text("ui.base_view.toolbar.add_record_plain"),
                TextStyle::Caption,
                if primary {
                    p.accent_text()
                } else {
                    p.foreground
                },
            );
        }
        Hit::ViewsMenu => {
            list.icon_centered(
                Rect::new(rect.left + 1.0, rect.top, rect.left + 20.0, rect.bottom),
                icon,
                16.0,
                icon_color,
            );
            list.icon_centered(
                Rect::new(
                    rect.right - 12.0,
                    rect.top + 9.0,
                    rect.right,
                    rect.bottom - 7.0,
                ),
                Icon::CHEVRON_DOWN,
                12.0,
                p.muted,
            );
        }
        Hit::View(i) => {
            let text_left = rect.left + 30.0;
            let has_text = rect.width() >= 43.0 && rect.right - 7.0 > text_left;
            let icon_rect = if has_text {
                Rect::new(rect.left + 7.0, rect.top, rect.left + 27.0, rect.bottom)
            } else {
                rect
            };
            list.icon_centered(
                icon_rect,
                icon,
                if has_text {
                    16.0
                } else {
                    rect.width().min(17.0)
                },
                if selected { p.accent_text() } else { p.muted },
            );
            if has_text {
                let name = &s.table().views[i].name;
                list.text(
                    Rect::new(text_left, rect.top, rect.right - 7.0, rect.bottom),
                    text::ellipsize(name, TextStyle::Caption, rect.width() - 38.0),
                    TextStyle::Caption,
                    if selected {
                        p.accent_text()
                    } else {
                        p.foreground
                    },
                );
            }
        }
        Hit::TablesMenu => {
            list.icon_centered(
                Rect::new(rect.left + 7.0, rect.top, rect.left + 27.0, rect.bottom),
                icon,
                16.0,
                icon_color,
            );
            list.icon_centered(
                Rect::new(
                    rect.right - 14.0,
                    rect.top + 8.0,
                    rect.right,
                    rect.bottom - 7.0,
                ),
                Icon::CHEVRON_DOWN,
                12.0,
                p.muted,
            );
        }
        Hit::Table(i) => {
            if rect.width() > 18.0 {
                list.text(
                    Rect::new(rect.left + 10.0, rect.top, rect.right - 8.0, rect.bottom),
                    text::ellipsize(
                        &s.document.tables[i].name,
                        TextStyle::Caption,
                        (rect.width() - 18.0).max(0.0),
                    ),
                    TextStyle::Caption,
                    if selected {
                        p.accent_text()
                    } else {
                        p.foreground
                    },
                )
            }
        }
        Hit::NewField => {
            list.icon_centered(rect, icon, 17.0, icon_color);
            list.icon_centered(
                Rect::new(
                    rect.right - 13.0,
                    rect.bottom - 13.0,
                    rect.right - 2.0,
                    rect.bottom - 2.0,
                ),
                Icon::PLUS,
                9.0,
                p.accent_text(),
            );
        }
        Hit::NewTable => list.icon_centered(rect, icon, 17.0, icon_color),
        _ => list.icon_centered(rect, icon, 17.0, icon_color),
    }
}

pub(super) fn paint(list: &mut DrawList, s: &State, l: &Layout, area: Rect, p: &Palette) {
    for (rect, hit) in &l.entries {
        let in_toolbar_band = rect.top <= area.top + HEIGHT || rect.top >= area.bottom - 72.0;
        if is_toolbar_hit(*hit)
            && in_toolbar_band
            && !(*hit == Hit::ToggleEditing && rect.top > area.top + HEIGHT)
        {
            paint_button(list, s, *rect, *hit, p);
        }
    }
}

pub(super) fn paint_tooltip_overlay(
    list: &mut DrawList,
    s: &State,
    l: &Layout,
    area: Rect,
    p: &Palette,
) {
    if s.popup.is_none() && s.detail.is_none() {
        paint_tooltip(list, s, l, area, p);
    }
}

fn paint_tooltip(list: &mut DrawList, s: &State, l: &Layout, area: Rect, p: &Palette) {
    let Some(hit) = s.hover.filter(|hit| is_toolbar_hit(*hit)) else {
        return;
    };
    let Some(anchor) = l.rect_of(hit) else {
        return;
    };
    let Some(label) = tooltip_text(s, hit) else {
        return;
    };
    let max_width = (area.width() - 16.0).max(1.0);
    let width = (text::measure(&label, TextStyle::Caption) + 20.0)
        .min(max_width)
        .max(1.0);
    let height = 28.0f32.min((area.height() - 16.0).max(1.0));
    let x = (anchor.left + anchor.width() * 0.5 - width * 0.5).clamp(
        area.left + 8.0,
        (area.right - width - 8.0).max(area.left + 8.0),
    );
    let below = anchor.bottom + 5.0;
    let preferred_y = if below + height <= area.bottom - 8.0 {
        below
    } else {
        (anchor.top - height - 5.0).max(area.top + 8.0)
    };
    let y = preferred_y.clamp(
        area.top + 8.0,
        (area.bottom - height - 8.0).max(area.top + 8.0),
    );
    let rect = Rect::new(x, y, x + width, y + height);
    list.popover_surface(rect, 6.0, p);
    list.text(
        Rect::new(rect.left + 10.0, rect.top, rect.right - 8.0, rect.bottom),
        text::ellipsize(&label, TextStyle::Caption, (rect.width() - 18.0).max(0.0)),
        TextStyle::Caption,
        p.foreground,
    );
}
