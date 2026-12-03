//! 生成数据表中的记录和字段菜单项。
use super::*;
use crate::ui::icons::Icon;

impl State {
    pub(super) fn menu_items(&self) -> Vec<MenuItem> {
        let mut items = Vec::new();
        let t = self.table();
        match self.popup {
            Some(Popup::Table) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.new_table"),
                    Choice::Edit(Edit::NewTable),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.rename_table"),
                    Choice::Edit(Edit::TableName),
                ));
                if self.document.tables.len() > 1 {
                    items.push(MenuItem::new(
                        mochi_i18n::text("ui.base_view.menu.delete_table"),
                        Choice::Edit(Edit::DeleteTable),
                    ));
                }
                for (i, table) in self.document.tables.iter().enumerate() {
                    let mut item = MenuItem::new(&table.name, Choice::Table(i));
                    item.checked = i == self.table_index();
                    items.push(item);
                }
            }
            Some(Popup::View) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.show_columns"),
                    Choice::Popup(Popup::Columns),
                ));
                if self.grid() {
                    items.push(MenuItem::new(
                        mochi_i18n::text("ui.base_view.menu.freeze_rows_columns"),
                        Choice::Popup(Popup::Freeze),
                    ));
                    items.push(MenuItem::new(
                        mochi_i18n::text("ui.base_view.menu.row_height"),
                        Choice::Popup(Popup::RowHeight),
                    ));
                }
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.export_view_xlsx"),
                    Choice::ExportXlsx,
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.new_view"),
                    Choice::Popup(Popup::NewView),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.duplicate_view"),
                    Choice::DuplicateView,
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.rename_view"),
                    Choice::Edit(Edit::ViewName),
                ));
                if t.views.len() > 1 {
                    items.push(MenuItem::new(
                        mochi_i18n::text("ui.base_view.menu.delete_view"),
                        Choice::Edit(Edit::DeleteView),
                    ));
                }
                for (i, view) in t.views.iter().enumerate() {
                    let mut item = MenuItem::new(&view.name, Choice::View(i));
                    item.checked = i == self.view_index();
                    items.push(item);
                }
            }
            Some(Popup::MoreToolbar) => items = toolbar::more_menu_items(self),
            Some(Popup::NewField) => {
                let quick = self.popup_anchor == Some(Hit::GridAddField);
                for (kind, key) in TYPES {
                    items.push(MenuItem::new(
                        mochi_i18n::text(key),
                        if quick {
                            Choice::QuickAddField(kind)
                        } else {
                            Choice::Edit(Edit::NewField(kind))
                        },
                    ));
                }
            }
            Some(Popup::NewView) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.view.grid"),
                    Choice::Edit(Edit::NewView(ViewType::Grid)),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.view.board"),
                    Choice::Edit(Edit::NewView(ViewType::Board)),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.view.calendar"),
                    Choice::Edit(Edit::NewView(ViewType::Calendar)),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.view.gallery"),
                    Choice::Edit(Edit::NewView(ViewType::Gallery)),
                ));
            }
            Some(Popup::Field(f)) => {
                let field = &t.fields[f];
                let is_folder_proj = mochi_core::folder_base::is_folder_projection(&self.document);
                let is_protected_folder_col = is_folder_proj
                    && (mochi_core::folder_base::is_file_name_field(field)
                        || mochi_core::folder_base::is_derived_folder_field(field));
                let is_derived_col =
                    is_folder_proj && mochi_core::folder_base::is_derived_folder_field(field);
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.rename_field"),
                    Choice::Edit(Edit::FieldName(f)),
                ));
                if field.field_type == FieldType::Formula {
                    items.push(MenuItem::new(
                        mochi_i18n::text("ui.base_view.prompt.formula_title"),
                        Choice::Edit(Edit::FieldFormula(f)),
                    ));
                }
                if !is_derived_col
                    && matches!(
                        field.field_type,
                        FieldType::SingleSelect | FieldType::MultiSelect
                    )
                {
                    items.push(MenuItem::new(
                        mochi_i18n::text("ui.base_view.menu.manage_options_colors"),
                        Choice::Popup(Popup::Options(f)),
                    ));
                }
                if !is_protected_folder_col {
                    for (kind, key) in TYPES {
                        let mut item = MenuItem::new(
                            mochi_i18n::message(
                                "ui.base_view.menu.field_type",
                                &[("name", mochi_i18n::text(key).to_owned())],
                            ),
                            Choice::SetType(f, kind),
                        );
                        item.checked = field.field_type == kind;
                        items.push(item);
                    }
                    if t.fields.len() > 1 {
                        items.push(MenuItem::new(
                            mochi_i18n::text("ui.base_view.menu.delete_field"),
                            Choice::Edit(Edit::DeleteField(f)),
                        ));
                    }
                }
            }
            Some(Popup::Options(f)) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.add_option"),
                    Choice::Edit(Edit::NewOption(f)),
                ));
                for (o, option) in t.fields[f].options.iter().enumerate() {
                    let mut item = MenuItem::new(&option.label, Choice::Popup(Popup::Option(f, o)));
                    item.color = Some(painting::option_color(option.color));
                    items.push(item);
                }
            }
            Some(Popup::Option(f, o)) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.edit_option_label"),
                    Choice::Edit(Edit::OptionName(f, o)),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.set_option_color"),
                    Choice::Popup(Popup::Color(f, o)),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.delete_option"),
                    Choice::Edit(Edit::DeleteOption(f, o)),
                ));
            }
            Some(Popup::Color(f, o)) => {
                for (color, key) in COLORS {
                    let mut item =
                        MenuItem::new(mochi_i18n::text(key), Choice::SetColor(f, o, color));
                    item.color = Some(painting::option_color(color));
                    item.checked = t.fields[f].options[o].color == color;
                    items.push(item);
                }
            }
            Some(Popup::Select(r, f)) => {
                let field = &t.fields[f];
                let value = t.records[r].values.get(&field.id).unwrap_or(&Value::Null);
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.clear_cell"),
                    Choice::ClearCell(r, f),
                ));
                for (o, option) in field.options.iter().enumerate() {
                    let mut item = MenuItem::new(&option.label, Choice::ToggleOption(r, f, o));
                    item.color = Some(painting::option_color(option.color));
                    item.checked = value.as_str() == Some(&option.id)
                        || value
                            .as_array()
                            .is_some_and(|v| v.iter().any(|v| v.as_str() == Some(&option.id)));
                    items.push(item);
                }
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.add_option"),
                    Choice::Edit(Edit::NewOption(f)),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.manage_options_colors"),
                    Choice::Popup(Popup::Options(f)),
                ));
            }
            Some(Popup::DateTime(..)) => {}
            Some(Popup::Record(r)) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.view_record_detail"),
                    Choice::ShowRecord(r),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.copy_record_link"),
                    Choice::CopyRecord(r),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.duplicate_record"),
                    Choice::DuplicateRecord(r),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.delete_record"),
                    Choice::Edit(Edit::DeleteRecord(r)),
                ));
            }
            Some(Popup::Reference(r, f)) => {
                items.push(MenuItem::new(
                    if self.reference_query.is_empty() {
                        mochi_i18n::text("ui.base_view.menu.search_reference").into()
                    } else {
                        mochi_i18n::message(
                            "ui.base_view.menu.search_reference_query",
                            &[("query", self.reference_query.clone())],
                        )
                    },
                    Choice::Edit(Edit::ReferenceSearch(r, f)),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.paste_mochi_link"),
                    Choice::Edit(Edit::ReferenceLink(r, f)),
                ));
                let values = t
                    .records
                    .get(r)
                    .and_then(|record| record.values.get(&t.fields[f].id))
                    .and_then(Value::as_array);
                let query = self.reference_query.to_lowercase();
                for (index, candidate) in self.reference_candidates.iter().enumerate() {
                    if !query.is_empty() && !candidate.label.to_lowercase().contains(&query) {
                        continue;
                    }
                    let mut item =
                        MenuItem::new(&candidate.label, Choice::ToggleReference(r, f, index));
                    item.checked = values.is_some_and(|urls| {
                        urls.iter().any(|url| url.as_str() == Some(&candidate.url))
                    });
                    items.push(item);
                }
            }
            Some(Popup::Sort) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.clear_sort"),
                    Choice::ClearSort,
                ));
                for (f, field) in t.fields.iter().enumerate() {
                    items.push(MenuItem::new(
                        mochi_i18n::message(
                            "ui.base_view.menu.sort_ascending",
                            &[("field", field.name.clone())],
                        ),
                        Choice::Sort(f, SortDirection::Asc),
                    ));
                    items.push(MenuItem::new(
                        mochi_i18n::message(
                            "ui.base_view.menu.sort_descending",
                            &[("field", field.name.clone())],
                        ),
                        Choice::Sort(f, SortDirection::Desc),
                    ));
                }
            }
            Some(Popup::RowHeight) => {
                let auto = self.view().auto_row_height;
                let current = grid_row_height(self);
                for (height, label) in GRID_ROW_HEIGHTS {
                    let mut item = MenuItem::new(
                        mochi_i18n::message(
                            "ui.base_view.menu.row_height_value",
                            &[
                                ("label", mochi_i18n::text(label).to_owned()),
                                ("pixels", (height as u32).to_string()),
                            ],
                        ),
                        Choice::SetRowHeight(height),
                    );
                    item.checked = !auto && (current - height).abs() < 0.5;
                    items.push(item);
                }
                let mut auto_item = MenuItem::new("自适应行高", Choice::SetAutoRowHeight);
                auto_item.separator_before = true;
                auto_item.checked = auto;
                items.push(auto_item);

                let current_cap =
                    self.view()
                        .max_row_height
                        .unwrap_or(DEFAULT_AUTO_MAX_ROW_HEIGHT as f64) as f32;
                for (idx, cap) in AUTO_MAX_ROW_HEIGHTS.into_iter().enumerate() {
                    let mut cap_item = MenuItem::new(
                        format!("自适应上限 · {} px", cap as u32),
                        Choice::SetMaxRowHeight(cap),
                    );
                    if idx == 0 {
                        cap_item.separator_before = true;
                    }
                    cap_item.checked = auto && (current_cap - cap).abs() < 0.5;
                    items.push(cap_item);
                }
                items.push(MenuItem::new(
                    "自定义自适应上限…",
                    Choice::Edit(Edit::MaxRowHeight),
                ));
            }
            Some(Popup::Columns) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.show_all_columns"),
                    Choice::ShowAllColumns,
                ));
                for (f, field) in t.fields.iter().enumerate() {
                    let mut item = MenuItem::new(&field.name, Choice::ToggleColumn(f));
                    item.checked = !self.view().hidden_field_ids.contains(&field.id);
                    items.push(item);
                }
            }
            Some(Popup::Freeze) => {
                items.push(MenuItem::new(
                    mochi_i18n::message(
                        "ui.base_view.menu.freeze_first_columns",
                        &[("count", self.view().frozen_columns.to_string())],
                    ),
                    Choice::Edit(Edit::FrozenColumns),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::message(
                        "ui.base_view.menu.freeze_first_rows",
                        &[("count", self.view().frozen_rows.to_string())],
                    ),
                    Choice::Edit(Edit::FrozenRows),
                ));
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.clear_freeze"),
                    Choice::ClearFreeze,
                ));
            }
            Some(Popup::Filter) => {
                items.push(MenuItem::new(
                    mochi_i18n::text("ui.base_view.menu.clear_filters"),
                    Choice::ClearFilter,
                ));
                for (f, field) in t.fields.iter().enumerate() {
                    items.push(MenuItem::new(
                        &field.name,
                        Choice::Popup(Popup::FilterOperator(f)),
                    ));
                }
            }
            Some(Popup::FilterOperator(f)) => {
                for (operator, key) in OPERATORS {
                    items.push(MenuItem::new(
                        mochi_i18n::text(key),
                        if matches!(
                            operator,
                            FilterOperator::IsEmpty | FilterOperator::IsNotEmpty
                        ) {
                            Choice::EmptyFilter(f, operator)
                        } else {
                            Choice::Edit(Edit::Filter(f, operator))
                        },
                    ));
                }
            }
            Some(Popup::Group) => {
                for (f, field) in t.fields.iter().enumerate() {
                    if field.field_type == FieldType::SingleSelect {
                        let mut item = MenuItem::new(&field.name, Choice::Group(f));
                        item.checked = self.view().group_by.as_deref() == Some(&field.id);
                        items.push(item);
                    }
                }
            }
            None => {}
        }
        if !self.editing {
            items.retain(|item| {
                matches!(
                    item.action,
                    Choice::Table(_)
                        | Choice::ToggleColumn(_)
                        | Choice::ShowAllColumns
                        | Choice::ClearFreeze
                        | Choice::ExportXlsx
                        | Choice::Popup(Popup::Columns | Popup::Freeze | Popup::RowHeight)
                        | Choice::Edit(Edit::FrozenRows | Edit::FrozenColumns | Edit::MaxRowHeight)
                        | Choice::SetRowHeight(_)
                        | Choice::SetAutoRowHeight
                        | Choice::SetMaxRowHeight(_)
                        | Choice::ToggleFieldTypes
                        | Choice::View(_)
                        | Choice::Sort(..)
                        | Choice::ClearSort
                        | Choice::ToolbarAction(
                            Hit::Filter
                                | Hit::Sort
                                | Hit::Columns
                                | Hit::Freeze
                                | Hit::RowHeight
                                | Hit::ExportXlsx
                                | Hit::Automations
                                | Hit::Group
                                | Hit::ToggleEditing
                                | Hit::ClearLocation
                        )
                        | Choice::EmptyFilter(..)
                        | Choice::ClearFilter
                        | Choice::Group(_)
                        | Choice::Popup(Popup::FilterOperator(_))
                        | Choice::Edit(Edit::Filter(..))
                        | Choice::ShowRecord(_)
                        | Choice::CopyRecord(_)
                )
            });
        }
        for item in &mut items {
            item.icon = item.icon.or_else(|| action_icon(&item.action));
            item.disabled |= self.exporting
                && matches!(
                    item.action,
                    Choice::ExportXlsx | Choice::ToolbarAction(Hit::ExportXlsx)
                );
            item.danger |= matches!(
                item.action,
                Choice::Edit(
                    Edit::DeleteTable
                        | Edit::DeleteView
                        | Edit::DeleteField(_)
                        | Edit::DeleteRecord(_)
                        | Edit::DeleteOption(..)
                )
            );
        }
        items
    }
}

/// Business actions provide meaning; the shared menu owns all presentation.
fn action_icon(action: &Choice) -> Option<Icon> {
    Some(match action {
        Choice::Edit(
            Edit::NewTable | Edit::NewField(_) | Edit::NewOption(_) | Edit::NewView(_),
        )
        | Choice::QuickAddField(_)
        | Choice::Popup(Popup::NewField | Popup::NewView) => Icon::PLUS,
        Choice::Edit(
            Edit::TableName
            | Edit::FieldName(_)
            | Edit::FieldFormula(_)
            | Edit::OptionName(..)
            | Edit::ViewName,
        ) => Icon::PENCIL_LINE,
        Choice::Edit(
            Edit::DeleteTable
            | Edit::DeleteView
            | Edit::DeleteField(_)
            | Edit::DeleteRecord(_)
            | Edit::DeleteOption(..),
        ) => Icon::TRASH2,
        Choice::Edit(Edit::FrozenRows)
        | Choice::SetRowHeight(_)
        | Choice::SetAutoRowHeight
        | Choice::SetMaxRowHeight(_)
        | Choice::Edit(Edit::MaxRowHeight)
        | Choice::Popup(Popup::RowHeight) => Icon::ROWS,
        Choice::ToggleFieldTypes => Icon::TAG,
        Choice::Edit(Edit::FrozenColumns)
        | Choice::ToggleColumn(_)
        | Choice::Popup(Popup::Columns | Popup::Field(_)) => Icon::COLUMNS,
        Choice::Edit(Edit::FieldType(..)) | Choice::SetType(..) => Icon::TYPE,
        Choice::Edit(Edit::Cell(..)) => Icon::PENCIL_LINE,
        Choice::Edit(Edit::Search | Edit::ReferenceSearch(..)) => Icon::SEARCH,
        Choice::Edit(Edit::ReferenceLink(..)) => Icon::CLIPBOARD_PASTE,
        Choice::Edit(Edit::Filter(..))
        | Choice::EmptyFilter(..)
        | Choice::Popup(Popup::Filter | Popup::FilterOperator(_)) => Icon::SLIDERS_HORIZONTAL,
        Choice::Table(_) | Choice::Popup(Popup::Table) => Icon::TABLE,
        Choice::View(_) | Choice::Popup(Popup::View) => Icon::LAYOUT_GRID,
        Choice::DuplicateView | Choice::DuplicateRecord(_) => Icon::COPY,
        Choice::CopyRecord(_)
        | Choice::ToggleReference(..)
        | Choice::Popup(Popup::Reference(..)) => Icon::LINK2,
        Choice::ShowRecord(_) => Icon::EYE,
        Choice::ShowAllColumns => Icon::EYE,
        Choice::Popup(Popup::Freeze) => Icon::PIN,
        Choice::Popup(Popup::Group) | Choice::Group(_) => Icon::SQUARE_KANBAN,
        Choice::Popup(Popup::Options(_) | Popup::Option(..)) => Icon::TAG,
        Choice::Popup(Popup::Color(..)) => Icon::PALETTE,
        Choice::Popup(Popup::Sort) => Icon::LIST_ORDERED,
        Choice::Sort(_, SortDirection::Asc) => Icon::ARROW_UP,
        Choice::Sort(_, SortDirection::Desc) => Icon::ARROW_DOWN,
        Choice::ClearSort | Choice::ClearFilter | Choice::ClearFreeze => Icon::ROTATE_CCW,
        Choice::ClearCell(..) => Icon::X,
        Choice::SetDateTime(..) | Choice::Popup(Popup::DateTime(..)) => Icon::CALENDAR,
        Choice::ExportXlsx => Icon::DOWNLOAD,
        Choice::Popup(Popup::MoreToolbar | Popup::Record(_)) => Icon::MORE_HORIZONTAL,
        Choice::SetColor(..)
        | Choice::ToggleOption(..)
        | Choice::Popup(Popup::Select(..))
        | Choice::ToolbarAction(_) => return None,
    })
}
