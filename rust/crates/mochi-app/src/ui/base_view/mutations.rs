//! 提交并应用数据表记录、字段和视图变更。
use super::*;

impl State {
    pub(super) fn prompt(&self, edit: Edit) -> Prompt {
        let t = self.table();
        let (title, description, value) = match edit {
            Edit::MaxRowHeight => {
                let current = self
                    .view()
                    .max_row_height
                    .unwrap_or(DEFAULT_AUTO_MAX_ROW_HEIGHT as f64)
                    .round() as u32;
                (
                    mochi_i18n::text("ui.base_view.mutations.max_row_height_title").to_owned(),
                    mochi_i18n::text("ui.base_view.mutations.max_row_height_hint").to_owned(),
                    Some(current.to_string()),
                )
            }
            Edit::FrozenRows | Edit::FrozenColumns => {
                let rows = edit == Edit::FrozenRows;
                (
                    if rows {
                        mochi_i18n::text("ui.base_view.prompt.freeze_rows_title")
                    } else {
                        mochi_i18n::text("ui.base_view.prompt.freeze_columns_title")
                    }
                    .into(),
                    mochi_i18n::text(if rows {
                        "ui.base_view.prompt.freeze_rows_hint"
                    } else {
                        "ui.base_view.prompt.freeze_columns_hint"
                    })
                    .into(),
                    Some(
                        if rows {
                            self.view().frozen_rows
                        } else {
                            self.view().frozen_columns
                        }
                        .to_string(),
                    ),
                )
            }
            Edit::NewTable => (
                mochi_i18n::text("ui.base_view.prompt.new_table_title").into(),
                mochi_i18n::text("ui.base_view.prompt.table_name_hint").into(),
                Some(String::new()),
            ),
            Edit::TableName => (
                mochi_i18n::text("ui.base_view.prompt.rename_table_title").into(),
                String::new(),
                Some(t.name.clone()),
            ),
            Edit::NewField(kind) => (
                mochi_i18n::message(
                    "ui.base_view.prompt.add_field_title",
                    &[("field_type", type_name(kind).to_owned())],
                ),
                mochi_i18n::text("ui.base_view.prompt.field_name_hint").into(),
                Some(String::new()),
            ),
            Edit::FieldName(f) => (
                mochi_i18n::text("ui.base_view.prompt.rename_field_title").into(),
                String::new(),
                Some(t.fields[f].name.clone()),
            ),
            Edit::FieldFormula(f) => (
                mochi_i18n::text("ui.base_view.prompt.formula_title").into(),
                mochi_i18n::text("ui.base_view.prompt.formula_hint").into(),
                Some(t.fields[f].formula.clone().unwrap_or_default()),
            ),
            Edit::FieldType(f, kind) => (
                mochi_i18n::text("ui.base_view.prompt.change_field_type_title").into(),
                mochi_i18n::message(
                    "ui.base_view.prompt.change_field_type_description",
                    &[
                        ("field", t.fields[f].name.clone()),
                        ("field_type", type_name(kind).to_owned()),
                    ],
                ),
                None,
            ),
            Edit::NewOption(_) => (
                mochi_i18n::text("ui.base_view.prompt.add_option_title").into(),
                mochi_i18n::text("ui.base_view.prompt.option_label_hint").into(),
                Some(String::new()),
            ),
            Edit::OptionName(f, o) => (
                mochi_i18n::text("ui.base_view.prompt.rename_option_title").into(),
                String::new(),
                Some(t.fields[f].options[o].label.clone()),
            ),
            Edit::NewView(kind) => (
                match kind {
                    ViewType::Grid => mochi_i18n::text("ui.base_view.prompt.new_grid_view_title"),
                    ViewType::Board => mochi_i18n::text("ui.base_view.prompt.new_board_view_title"),
                    ViewType::Calendar => {
                        mochi_i18n::text("ui.base_view.prompt.new_calendar_view_title")
                    }
                    ViewType::Gallery => {
                        mochi_i18n::text("ui.base_view.prompt.new_gallery_view_title")
                    }
                }
                .into(),
                mochi_i18n::text("ui.base_view.prompt.view_name_hint").into(),
                Some(String::new()),
            ),
            Edit::ViewName => (
                mochi_i18n::text("ui.base_view.prompt.rename_view_title").into(),
                String::new(),
                Some(self.view().name.clone()),
            ),
            Edit::Cell(r, f) => {
                let field = &t.fields[f];
                let value = t.records[r].values.get(&field.id).unwrap_or(&Value::Null);
                let hint = match field.field_type {
                    FieldType::Number => mochi_i18n::text("ui.base_view.prompt.number_hint"),
                    FieldType::Date => mochi_i18n::text("ui.base_view.prompt.date_hint"),
                    FieldType::DateTime => mochi_i18n::text("ui.base_view.prompt.datetime_hint"),
                    FieldType::DateRange => mochi_i18n::text("ui.base_view.prompt.date_range_hint"),
                    FieldType::Progress => mochi_i18n::text("ui.base_view.prompt.progress_hint"),
                    FieldType::Url => mochi_i18n::text("ui.base_view.prompt.url_hint"),
                    _ => mochi_i18n::text("ui.base_view.prompt.value_hint"),
                };
                (
                    field.name.clone(),
                    hint.into(),
                    Some(if value.is_null() {
                        String::new()
                    } else if field.field_type == FieldType::DateRange {
                        format_cell_value(field, value)
                    } else if let Some(s) = value.as_str() {
                        s.into()
                    } else {
                        value.to_string()
                    }),
                )
            }
            Edit::Search => (
                mochi_i18n::text("ui.base_view.prompt.search_records_title").into(),
                mochi_i18n::text("ui.base_view.prompt.search_records_hint").into(),
                Some(self.query.clone()),
            ),
            Edit::ReferenceSearch(..) => (
                mochi_i18n::text("ui.base_view.prompt.search_references_title").into(),
                mochi_i18n::text("ui.base_view.prompt.search_references_hint").into(),
                Some(self.reference_query.clone()),
            ),
            Edit::ReferenceLink(..) => (
                mochi_i18n::text("ui.base_view.prompt.paste_mochi_link_title").into(),
                mochi_i18n::text("ui.base_view.prompt.paste_mochi_link_hint").into(),
                Some(String::new()),
            ),
            Edit::Filter(f, op) => (
                mochi_i18n::message(
                    "ui.base_view.prompt.filter_title",
                    &[("field", t.fields[f].name.clone())],
                ),
                mochi_i18n::message(
                    "ui.base_view.prompt.filter_description",
                    &[(
                        "operator",
                        mochi_i18n::text(
                            OPERATORS
                                .iter()
                                .find(|(o, _)| *o == op)
                                .map(|(_, key)| *key)
                                .unwrap_or("ui.base_view.operator.contains"),
                        )
                        .to_owned(),
                    )],
                ),
                Some(String::new()),
            ),
            Edit::DeleteTable => (
                mochi_i18n::text("ui.base_view.prompt.delete_table_title").into(),
                mochi_i18n::message(
                    "ui.base_view.prompt.delete_table_description",
                    &[
                        ("table", t.name.clone()),
                        ("count", t.records.len().to_string()),
                    ],
                ),
                None,
            ),
            Edit::DeleteView => (
                mochi_i18n::text("ui.base_view.prompt.delete_view_title").into(),
                mochi_i18n::message(
                    "ui.base_view.prompt.delete_view_description",
                    &[("view", self.view().name.clone())],
                ),
                None,
            ),
            Edit::DeleteField(f) => (
                mochi_i18n::text("ui.base_view.prompt.delete_field_title").into(),
                mochi_i18n::message(
                    "ui.base_view.prompt.delete_field_description",
                    &[("field", t.fields[f].name.clone())],
                ),
                None,
            ),
            Edit::DeleteRecord(r) => {
                let description = if mochi_core::folder_base::is_folder_projection(&self.document) {
                    let src = t
                        .records
                        .get(r)
                        .and_then(|rec| {
                            rec.extra
                                .get(mochi_core::folder_base::SOURCE_FILE_KEY)
                                .and_then(Value::as_str)
                        })
                        .unwrap_or("");
                    if src.is_empty() {
                        mochi_i18n::text("ui.base_view.mutations.delete_folder_record_confirm")
                            .to_owned()
                    } else {
                        mochi_i18n::message(
                            "ui.base_view.mutations.delete_folder_record_with_file_confirm",
                            &[("file", src.to_owned())],
                        )
                    }
                } else {
                    mochi_i18n::text("ui.base_view.prompt.delete_record_confirm").into()
                };
                (
                    mochi_i18n::text("ui.base_view.prompt.delete_record_title").into(),
                    description,
                    None,
                )
            }
            Edit::DeleteOption(f, o) => (
                mochi_i18n::text("ui.base_view.prompt.delete_option_title").into(),
                mochi_i18n::message(
                    "ui.base_view.prompt.delete_option_description",
                    &[("option", t.fields[f].options[o].label.clone())],
                ),
                None,
            ),
        };
        Prompt {
            edit,
            title,
            description,
            value,
        }
    }

    pub fn submit(&mut self, edit: Edit, text: &str) -> Result<(), String> {
        // 改动实时状态前先校验候选文档，包括类型相关的值。
        let t = self.table();
        let valid = match edit {
            Edit::FieldName(f)
            | Edit::FieldFormula(f)
            | Edit::FieldType(f, _)
            | Edit::NewOption(f)
            | Edit::DeleteField(f)
            | Edit::Filter(f, _) => f < t.fields.len(),
            Edit::OptionName(f, o) | Edit::DeleteOption(f, o) => {
                t.fields.get(f).is_some_and(|field| o < field.options.len())
            }
            Edit::Cell(r, f) | Edit::ReferenceSearch(r, f) | Edit::ReferenceLink(r, f) => {
                r < t.records.len() && f < t.fields.len()
            }
            Edit::DeleteRecord(r) => r < t.records.len(),
            _ => true,
        };
        if !valid {
            return Err(mochi_i18n::text("ui.base_view.error.table_changed").into());
        }
        let mut candidate = self.clone();
        candidate.apply(edit, text)?;
        serialize_base_document(&candidate.document).map_err(|e| e.to_string())?;
        candidate.changed();
        if matches!(edit, Edit::Search | Edit::ReferenceSearch(..)) {
            candidate.dirty = self.dirty;
        }
        *self = candidate;
        Ok(())
    }

    pub(super) fn apply(&mut self, edit: Edit, text: &str) -> Result<(), String> {
        let name = text.trim();
        if !matches!(
            edit,
            Edit::Cell(..)
                | Edit::FieldFormula(..)
                | Edit::Search
                | Edit::Filter(..)
                | Edit::DeleteTable
                | Edit::DeleteView
                | Edit::DeleteField(..)
                | Edit::DeleteRecord(..)
                | Edit::DeleteOption(..)
                | Edit::FieldType(..)
                | Edit::ReferenceSearch(..)
                | Edit::ReferenceLink(..)
        ) && name.is_empty()
        {
            return Err(mochi_i18n::text("ui.base_view.error.name_required").into());
        }
        match edit {
            Edit::MaxRowHeight => {
                let cap = name.parse::<f64>().map_err(|_| {
                    mochi_i18n::text("ui.base_view.mutations.max_row_height_invalid").to_owned()
                })?;
                if !(48.0..=480.0).contains(&cap) {
                    return Err(
                        mochi_i18n::text("ui.base_view.mutations.max_row_height_range").to_owned(),
                    );
                }
                let v = self.view_mut();
                v.auto_row_height = true;
                v.max_row_height = Some(cap);
                self.scroll_y = 0.0;
            }
            Edit::FrozenRows | Edit::FrozenColumns => {
                let count = name
                    .parse::<u32>()
                    .map_err(|_| mochi_i18n::text("ui.base_view.error.freeze_count_invalid"))?;
                let max = if edit == Edit::FrozenRows {
                    self.visible_records().len()
                } else {
                    self.visible_fields().len()
                };
                if count as usize > max {
                    return Err(mochi_i18n::message(
                        "ui.base_view.error.freeze_limit",
                        &[("max", max.to_string())],
                    ));
                }
                if edit == Edit::FrozenRows {
                    self.view_mut().frozen_rows = count;
                } else {
                    self.view_mut().frozen_columns = count;
                }
                self.scroll_x = 0.0;
                self.scroll_y = 0.0;
            }
            Edit::NewTable => {
                let t = create_base_table(name);
                self.document.active_table_id = Some(t.id.clone());
                self.document.tables.push(t);
                self.scroll_x = 0.0;
                self.scroll_y = 0.0;
            }
            Edit::TableName => self.table_mut().name = name.into(),
            Edit::NewField(kind) => self.table_mut().fields.push(create_base_field(kind, name)),
            Edit::FieldName(f) => self.table_mut().fields[f].name = name.into(),
            Edit::FieldFormula(f) => {
                self.table_mut().fields[f].formula =
                    (!text.trim().is_empty()).then(|| text.trim().into());
            }
            Edit::FieldType(f, kind) => {
                let field = &self.table().fields[f];
                if mochi_core::folder_base::is_folder_projection(&self.document)
                    && (mochi_core::folder_base::is_file_name_field(field)
                        || mochi_core::folder_base::is_derived_folder_field(field))
                {
                    return Err(mochi_i18n::text(
                        "ui.base_view.mutations.system_field_type_locked",
                    )
                    .to_owned());
                }
                let id = field.id.clone();
                convert_base_field_type(self.table_mut(), &id, kind)
                    .map_err(|error| error.to_string())?;
            }
            Edit::NewOption(f) => self.table_mut().fields[f].options.push(BaseOption {
                id: create_id("opt"),
                label: name.into(),
                color: OptionColor::Blue,
                ..Default::default()
            }),
            Edit::OptionName(f, o) => self.table_mut().fields[f].options[o].label = name.into(),
            Edit::NewView(kind) => {
                let mut view = create_base_view(name, kind);
                if kind == ViewType::Board {
                    view.group_by = self
                        .table()
                        .fields
                        .iter()
                        .find(|f| f.field_type == FieldType::SingleSelect)
                        .map(|f| f.id.clone());
                }
                let id = view.id.clone();
                self.table_mut().views.push(view);
                self.table_mut().active_view_id = Some(id);
                self.scroll_x = 0.0;
                self.scroll_y = 0.0;
            }
            Edit::ViewName => self.view_mut().name = name.into(),
            Edit::Cell(r, f) => {
                let field = &self.table().fields[f];
                if mochi_core::folder_base::is_folder_projection(&self.document)
                    && mochi_core::folder_base::is_derived_folder_field(field)
                {
                    return Ok(());
                }
                let id = field.id.clone();
                let value = if name.is_empty() {
                    Value::Null
                } else {
                    match field.field_type {
                        FieldType::DateTime => json!(normalize_date_time_input(name)
                            .ok_or(mochi_i18n::text("ui.base_view.error.datetime_invalid"))?),
                        FieldType::DateRange => normalize_date_range_input(name).ok_or(
                            mochi_i18n::text("ui.base_view.error.date_range_invalid_order"),
                        )?,
                        FieldType::Number | FieldType::Progress => {
                            let n = name.parse::<f64>().map_err(|_| {
                                mochi_i18n::text("ui.base_view.error.number_invalid")
                            })?;
                            if !n.is_finite() {
                                return Err(mochi_i18n::text(
                                    "ui.base_view.error.number_non_finite",
                                )
                                .into());
                            }
                            if field.field_type == FieldType::Progress
                                && !(0.0..=100.0).contains(&n)
                            {
                                return Err(mochi_i18n::text(
                                    "ui.base_view.error.progress_out_of_range",
                                )
                                .into());
                            }
                            json!(n)
                        }
                        _ => json!(text),
                    }
                };
                let record = &mut self.table_mut().records[r];
                record.values.insert(id, value);
                mochi_core::base::touch_record_updated(record);
            }
            Edit::Search => {
                self.query = text.into();
                self.scroll_y = 0.0;
            }
            Edit::ReferenceSearch(..) => self.reference_query = text.into(),
            Edit::ReferenceLink(r, f) => {
                if !is_valid_base_reference(name) {
                    return Err(
                        mochi_i18n::text("ui.base_view.error.mochi_reference_invalid").into(),
                    );
                }
                let id = self.table().fields[f].id.clone();
                let record = &mut self.table_mut().records[r];
                let mut urls = record
                    .values
                    .get(&id)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if !urls.iter().any(|url| url.as_str() == Some(name)) {
                    urls.push(json!(name));
                }
                record.values.insert(id, json!(urls));
                mochi_core::base::touch_record_updated(record);
            }
            Edit::Filter(f, operator) => {
                let field = &self.table().fields[f];
                let id = field.id.clone();
                let value = match field.field_type {
                    FieldType::DateTime if operator != FilterOperator::Contains => {
                        json!(normalize_date_time_input(name).ok_or(mochi_i18n::text(
                            "ui.base_view.error.datetime_invalid_short"
                        ))?)
                    }
                    FieldType::DateRange if operator != FilterOperator::Contains => {
                        normalize_date_range_input(name)
                            .ok_or(mochi_i18n::text("ui.base_view.error.date_range_invalid"))?
                    }
                    FieldType::Number | FieldType::Progress
                        if operator != FilterOperator::Contains =>
                    {
                        let number = name
                            .parse::<f64>()
                            .map_err(|_| mochi_i18n::text("ui.base_view.error.number_invalid"))?;
                        if !number.is_finite() {
                            return Err(
                                mochi_i18n::text("ui.base_view.error.number_non_finite").into()
                            );
                        }
                        json!(number)
                    }
                    FieldType::Checkbox if operator != FilterOperator::Contains => {
                        json!(match name {
                            "true" | "1" | "是" => true,
                            "false" | "0" | "否" => false,
                            _ =>
                                return Err(
                                    mochi_i18n::text("ui.base_view.error.boolean_invalid").into()
                                ),
                        })
                    }
                    FieldType::SingleSelect | FieldType::MultiSelect
                        if operator != FilterOperator::Contains =>
                    {
                        let option = field
                            .options
                            .iter()
                            .find(|o| o.label == name || o.id == name)
                            .ok_or(mochi_i18n::text("ui.base_view.error.option_not_found"))?;
                        json!(option.id)
                    }
                    _ => json!(text),
                };
                self.view_mut().filters.push(BaseFilter {
                    field_id: id,
                    operator,
                    value: Some(value),
                    ..Default::default()
                });
                self.scroll_y = 0.0;
            }
            Edit::DeleteTable => {
                if self.document.tables.len() <= 1 {
                    return Err(mochi_i18n::text("ui.base_view.error.keep_one_table").into());
                }
                let i = self.table_index();
                self.document.tables.remove(i);
                self.document.active_table_id = Some(self.document.tables[0].id.clone());
                self.scroll_x = 0.0;
                self.scroll_y = 0.0;
            }
            Edit::DeleteView => {
                if self.table().views.len() <= 1 {
                    return Err(mochi_i18n::text("ui.base_view.error.keep_one_view").into());
                }
                let i = self.view_index();
                self.table_mut().views.remove(i);
                let id = self.table().views[0].id.clone();
                self.table_mut().active_view_id = Some(id);
            }
            Edit::DeleteField(f) => {
                if mochi_core::folder_base::is_folder_projection(&self.document)
                    && (mochi_core::folder_base::is_file_name_field(&self.table().fields[f])
                        || mochi_core::folder_base::is_derived_folder_field(
                            &self.table().fields[f],
                        ))
                {
                    return Err(mochi_i18n::text(
                        "ui.base_view.mutations.system_field_delete_locked",
                    )
                    .to_owned());
                }
                if self.table().fields.len() <= 1 {
                    return Err(mochi_i18n::text("ui.base_view.error.keep_one_field").into());
                }
                let table = self.table_mut();
                let id = table.fields.remove(f).id;
                for r in &mut table.records {
                    r.values.remove(&id);
                }
                for v in &mut table.views {
                    v.hidden_field_ids.retain(|hidden| hidden != &id);
                    if table
                        .fields
                        .iter()
                        .all(|field| v.hidden_field_ids.contains(&field.id))
                    {
                        v.hidden_field_ids.clear();
                    }
                    v.sorts.retain(|s| s.field_id != id);
                    v.filters.retain(|s| s.field_id != id);
                    if v.group_by.as_deref() == Some(&id) {
                        v.group_by = None;
                    }
                }
            }
            Edit::DeleteRecord(r) => {
                self.table_mut().records.remove(r);
            }
            Edit::DeleteOption(f, o) => {
                let table = self.table_mut();
                let field = &mut table.fields[f];
                let id = field.options.remove(o).id;
                for r in &mut table.records {
                    if let Some(v) = r.values.get_mut(&field.id) {
                        if v.as_str() == Some(&id) {
                            *v = Value::Null;
                        } else if let Some(values) = v.as_array_mut() {
                            values.retain(|v| v.as_str() != Some(&id));
                        }
                    }
                }
                for view in &mut table.views {
                    view.filters.retain(|filter| {
                        filter.field_id != field.id
                            || !filter.value.as_ref().is_some_and(|v| {
                                v.as_str() == Some(&id)
                                    || v.as_array().is_some_and(|values| {
                                        values.iter().any(|value| value.as_str() == Some(&id))
                                    })
                            })
                    });
                }
            }
        }
        self.popup = match edit {
            Edit::ReferenceSearch(r, f) | Edit::ReferenceLink(r, f) => Some(Popup::Reference(r, f)),
            _ => None,
        };
        Ok(())
    }
}
