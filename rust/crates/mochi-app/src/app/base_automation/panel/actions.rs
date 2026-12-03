impl App {
    pub(in crate::app) fn open_automations(&mut self) {
        self.save_active();
        let Some((path, viewer::Content::Base(state))) = self.viewer_tab() else {
            return;
        };
        if state.has_unsaved_changes() {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Automation,
                mochi_i18n::text("app.automation.save_table_first"),
            );
            return;
        }
        let path = match path.canonicalize() {
            Ok(p) => p,
            Err(_) => return,
        };
        let table_id = state.table().id.clone();
        let view_id = state.view().id.clone();
        let record = state
            .selected
            .and_then(|(r, _)| state.table().records.get(r))
            .map(|r| r.id.clone());
        let original = match std::fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(e) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Automation,
                    e.to_string(),
                );
                return;
            }
        };
        let document = match model::parse_base_document(&original) {
            Ok(doc) => doc,
            Err(e) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Automation,
                    e.to_string(),
                );
                return;
            }
        };
        if original.len() as u64 > engine::MAX_FILE_BYTES {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Automation,
                mochi_i18n::text("app.automation.file_too_large"),
            );
            return;
        }
        if engine::scope(&document, &table_id, &view_id).is_err() {
            self.show_global_error_in(
                crate::ui::notifications::Category::Automation,
                mochi_i18n::text("app.automation.view_changed"),
            );
            return;
        }
        self.automation.panel = Some(Panel {
            granted: authorized(&grants(&self.settings), &path),
            path,
            original,
            document,
            table_id,
            view_id,
            draft: None,
            initial_draft: None,
            choices: vec![],
            record,
            preview: None,
            message: vec![],
            logs: false,
            scroll: 0.0,
            focused: None,
            hover: None,
        });
        self.overlays.menu = None;
        self.focus = Focus::Main;
        self.invalidate_main();
    }
    pub(in crate::app) fn paint_automations(&mut self, p: &theme::Palette) {
        let Some(panel) = &self.automation.panel else {
            return;
        };
        let viewport = self.renderer.viewport();
        let layout = panel.layout(viewport);
        self.list.rect_alpha(viewport, 0x000000, 0.28);
        self.list.rounded_rect(layout.area, 10.0, p.surface);
        self.list.rounded_border(layout.area, 10.0, p.border);
        self.list.text(
            Rect::new(
                layout.area.left + 22.0,
                layout.area.top + 16.0,
                layout.close.left - 12.0,
                layout.area.top + 44.0,
            ),
            mochi_i18n::text("app.automation.title"),
            TextStyle::Large,
            p.foreground,
        );
        self.list.text(
            Rect::new(
                layout.area.left + 22.0,
                layout.area.top + 52.0,
                layout.area.right - 20.0,
                layout.area.top + 78.0,
            ),
            crate::ui::text::ellipsize(
                &mochi_i18n::message(
                    "app.automation.subtitle",
                    &[
                        ("table", panel.table().name.clone()),
                        ("view", panel.view().name.clone()),
                    ],
                ),
                TextStyle::Caption,
                layout.area.width() - 44.0,
            ),
            TextStyle::Caption,
            p.muted,
        );
        self.list
            .icon_centered(layout.close, Icon::X, 18.0, p.muted);
        self.list.hline(
            layout.area.left,
            layout.area.right,
            layout.body.top - 8.0,
            p.border,
        );
        self.list.push_clip(layout.body);
        for (i, (r, row)) in layout.rows.iter().enumerate() {
            if r.intersect(&layout.body).is_empty() {
                continue;
            }
            let hovered = row.hit.is_some() && panel.hover == row.hit;
            paint_row(&mut self.list, *r, row, hovered, p);
            if panel.focused == Some(i) && row.hit.is_some() {
                self.list.rounded_border(*r, 7.0, p.accent);
            }
        }
        self.list.pop_clip();
        if layout.max_scroll > 0.0 {
            let h = (layout.body.height() * layout.body.height()
                / (layout.body.height() + layout.max_scroll))
                .max(20.0);
            let y = layout.body.top
                + (layout.body.height() - h) * panel.scroll.clamp(0.0, layout.max_scroll)
                    / layout.max_scroll;
            self.list.rounded_rect(
                Rect::from_size(layout.area.right - 9.0, y, 3.0, h),
                1.5,
                p.border,
            );
        }
    }
    pub(in crate::app) fn automation_click(&mut self, x: f32, y: f32) {
        let hit = self
            .automation
            .panel
            .as_ref()
            .and_then(|p| p.hit(self.renderer.viewport(), x, y));
        if let Some(hit) = hit {
            self.automation_activate(hit);
        }
    }
    pub(in crate::app) fn automation_hover(&mut self, x: f32, y: f32) -> bool {
        let viewport = self.renderer.viewport();
        let Some(panel) = self.automation.panel.as_mut() else {
            return false;
        };
        let hit = panel.hit(viewport, x, y);
        let changed = panel.hover != hit;
        panel.hover = hit;
        changed
    }
    pub(in crate::app) fn automation_wheel(&mut self, delta: i16) {
        let viewport = self.renderer.viewport();
        if let Some(panel) = &mut self.automation.panel {
            let max = panel.layout(viewport).max_scroll;
            panel.scroll = (panel.scroll - f32::from(delta) / 120.0 * 126.0).clamp(0.0, max);
        }
    }
    pub(in crate::app) fn automation_key(&mut self, key: u16, shift: bool) -> bool {
        if self.automation.panel.is_none() {
            return false;
        }
        if key == 0x1b {
            self.automation_activate(
                if self
                    .automation
                    .panel
                    .as_ref()
                    .is_some_and(|p| !p.choices.is_empty())
                {
                    Hit::CancelChoice
                } else {
                    Hit::Close
                },
            );
            return true;
        }
        if key == 0x09 || key == 0x26 || key == 0x28 {
            let viewport = self.renderer.viewport();
            let p = self.automation.panel.as_mut().unwrap();
            let lay = p.layout(viewport);
            let indices: Vec<_> = lay
                .rows
                .iter()
                .enumerate()
                .filter(|(_, (_, r))| r.hit.is_some())
                .map(|(i, _)| i)
                .collect();
            if !indices.is_empty() {
                let reverse = key == 0x26 || (key == 0x09 && shift);
                let index = p.focused.and_then(|i| indices.iter().position(|x| *x == i));
                let next = match index {
                    Some(i) if reverse => (i + indices.len() - 1) % indices.len(),
                    Some(i) => (i + 1) % indices.len(),
                    None => 0,
                };
                let selected = indices[next];
                p.focused = Some(selected);
                let r = lay.rows[selected].0;
                if r.top < lay.body.top {
                    p.scroll = (p.scroll - (lay.body.top - r.top)).max(0.0);
                } else if r.bottom > lay.body.bottom {
                    p.scroll = (p.scroll + r.bottom - lay.body.bottom).min(lay.max_scroll);
                }
            }
        } else if key == 0x0d || key == 0x20 {
            let hit = self
                .automation
                .panel
                .as_ref()
                .and_then(|p| p.focused.and_then(|i| p.rows().get(i).and_then(|r| r.hit)));
            if let Some(hit) = hit {
                self.automation_activate(hit);
            }
        }
        true
    }
    fn automation_text(
        &mut self,
        edit: TextEdit,
        title: &str,
        value: Option<String>,
        description: &str,
    ) {
        self.overlays.dialog = Some(Dialog {
            title: title.into(),
            description: description.into(),
            field: value.map(|s| TextField::new("").with_text(&s)),
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.common.confirm").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::AutomationText(edit),
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }
    fn automation_activate(&mut self, hit: Hit) {
        let Some(mut panel) = self.automation.panel.take() else {
            return;
        };
        panel.hover = None;
        let mut text: Option<(TextEdit, String, Option<String>, String)> = None;
        let mut save = None;
        let mut run = false;
        match hit {
            Hit::Close | Hit::Back if panel.changed() => {
                text = Some((
                    TextEdit::Discard(hit == Hit::Close),
                    mochi_i18n::text("app.automation.discard_title").into(),
                    None,
                    mochi_i18n::text("app.automation.discard_description").into(),
                ));
            }
            Hit::Close => {
                self.focus = Focus::Main;
                return;
            }
            Hit::Back => {
                panel.draft = None;
                panel.initial_draft = None;
                panel.preview = None;
                panel.scroll = 0.0;
                panel.message.clear();
            }
            Hit::New => {
                panel.draft = Some(Rule {
                    id: model::create_id("automation"),
                    name: mochi_i18n::text("app.automation.default_name").into(),
                    enabled: false,
                    trigger: Trigger::RecordCreated,
                    conditions: vec![],
                    actions: vec![Action::UpdateRecord {
                        values: BTreeMap::new(),
                    }],
                });
                panel.initial_draft = panel.draft.clone();
                panel.scroll = 0.0;
                panel.message.clear();
            }
            Hit::Rule(i) => {
                panel.draft = engine::rules(panel.view())
                    .ok()
                    .and_then(|r| r.get(i).cloned());
                panel.initial_draft = panel.draft.clone();
                panel.scroll = 0.0;
                panel.preview = None;
                panel.message.clear();
            }
            Hit::Name => {
                text = Some((
                    TextEdit::Name,
                    mochi_i18n::text("app.automation.name_title").into(),
                    panel.draft.as_ref().map(|r| r.name.clone()),
                    mochi_i18n::text("app.automation.name_description").into(),
                ));
            }
            Hit::Trigger => {
                let fields = panel
                    .table()
                    .fields
                    .first()
                    .map(|f| vec![f.id.clone()])
                    .unwrap_or_default();
                panel.choices = vec![
                    Trigger::Manual,
                    Trigger::RecordCreated,
                    Trigger::RecordUpdated { field_ids: fields },
                    Trigger::EnterView,
                    Trigger::Interval {
                        minutes: 60,
                        start_at: engine::now_ms() + 60_000,
                    },
                ]
                .into_iter()
                .map(|t| (trigger_label(&t).into(), Change::Trigger(t)))
                .collect();
                panel.scroll = 0.0;
            }
            Hit::Watch => {
                let watched = match &panel.draft.as_ref().unwrap().trigger {
                    Trigger::RecordUpdated { field_ids } => field_ids.clone(),
                    _ => vec![],
                };
                panel.choices = panel
                    .table()
                    .fields
                    .iter()
                    .map(|f| {
                        (
                            format!(
                                "{} {}",
                                if watched.contains(&f.id) {
                                    "✓"
                                } else {
                                    "＋"
                                },
                                f.name
                            ),
                            Change::Watch(f.id.clone()),
                        )
                    })
                    .collect();
                panel.scroll = 0.0;
            }
            Hit::Minutes => {
                if let Trigger::Interval { minutes, .. } = panel.draft.as_ref().unwrap().trigger {
                    text = Some((
                        TextEdit::Minutes,
                        mochi_i18n::text("app.automation.interval_title").into(),
                        Some(minutes.to_string()),
                        mochi_i18n::text("app.automation.interval_description").into(),
                    ));
                }
            }
            Hit::StartAt => {
                if let Trigger::Interval { start_at, .. } = panel.draft.as_ref().unwrap().trigger {
                    text = Some((
                        TextEdit::StartAt,
                        mochi_i18n::text("app.automation.start_time_title").into(),
                        Some(
                            chrono::DateTime::from_timestamp_millis(start_at as i64)
                                .map(|time| time.to_rfc3339())
                                .unwrap_or_else(|| start_at.to_string()),
                        ),
                        mochi_i18n::text("app.automation.start_time_description").into(),
                    ));
                }
            }
            Hit::AddCondition => {
                let field = panel.table().fields.first().map(|f| f.id.clone());
                if let Some(id) = field {
                    let r = panel.draft.as_mut().unwrap();
                    if r.conditions.len() < 20 {
                        r.conditions.push(BaseFilter {
                            field_id: id,
                            operator: FilterOperator::IsNotEmpty,
                            ..Default::default()
                        });
                        panel.edit_changed();
                    }
                }
            }
            Hit::ConditionField(i) => {
                panel.choices = panel
                    .table()
                    .fields
                    .iter()
                    .map(|f| (f.name.clone(), Change::ConditionField(i, f.id.clone())))
                    .collect();
                panel.scroll = 0.0;
            }
            Hit::Operator(i) => {
                panel.choices = [
                    FilterOperator::Contains,
                    FilterOperator::Equals,
                    FilterOperator::NotEquals,
                    FilterOperator::IsEmpty,
                    FilterOperator::IsNotEmpty,
                ]
                .into_iter()
                .map(|o| (operator_label(o).into(), Change::Operator(i, o)))
                .collect();
                panel.scroll = 0.0;
            }
            Hit::ConditionValue(i) => {
                let c = &panel.draft.as_ref().unwrap().conditions[i];
                let field = panel.table().fields.iter().find(|f| f.id == c.field_id);
                if field.is_some_and(|f| !f.options.is_empty()) {
                    panel.choices = field
                        .unwrap()
                        .options
                        .iter()
                        .map(|o| {
                            (
                                o.label.clone(),
                                Change::ConditionValue(i, serde_json::json!(o.id)),
                            )
                        })
                        .collect();
                    panel.scroll = 0.0;
                } else {
                    text = Some((
                        TextEdit::Condition(i),
                        mochi_i18n::text("app.automation.condition_value_title").into(),
                        Some(display_value(
                            c.value.as_ref().unwrap_or(&serde_json::Value::Null),
                        )),
                        mochi_i18n::text("app.automation.condition_value_description").into(),
                    ));
                }
            }
            Hit::RemoveCondition(i) => {
                panel.draft.as_mut().unwrap().conditions.remove(i);
                panel.edit_changed();
            }
            Hit::AddAction => {
                let r = panel.draft.as_mut().unwrap();
                if r.actions.len() < 16 {
                    r.actions.push(Action::UpdateRecord {
                        values: BTreeMap::new(),
                    });
                    panel.edit_changed();
                }
            }
            Hit::RemoveAction(i) => {
                panel.draft.as_mut().unwrap().actions.remove(i);
                panel.edit_changed();
            }
            Hit::ActionType(i) => {
                panel.choices = vec![(
                    mochi_i18n::text("app.automation.action_update_choice").into(),
                    Change::ActionType(i, None),
                )];
                panel.choices.extend(panel.document.tables.iter().map(|t| {
                    (
                        mochi_i18n::message(
                            "app.automation.action_create_choice",
                            &[("table", t.name.clone())],
                        ),
                        Change::ActionType(i, Some(t.id.clone())),
                    )
                }));
                panel.choices.push((
                    mochi_i18n::text("app.automation.action_notify_choice").into(),
                    Change::NotifyAction(i),
                ));
                panel.scroll = 0.0;
            }
            Hit::NotifyMessage(i) => {
                let current = match panel.draft.as_ref().and_then(|r| r.actions.get(i)) {
                    Some(Action::Notify { message }) => Some(message.clone()),
                    _ => None,
                };
                text = Some((
                    TextEdit::NotifyMessage(i),
                    mochi_i18n::text("app.automation.notify_title_edit").into(),
                    current,
                    mochi_i18n::text("app.automation.notify_description").into(),
                ));
            }
            Hit::AddValue(i) => {
                panel.choices = panel
                    .target(i)
                    .fields
                    .iter()
                    .map(|f| (f.name.clone(), Change::AddValue(i, f.id.clone())))
                    .collect();
                panel.scroll = 0.0;
            }
            Hit::Value(i, j) => {
                let id = values_mut(panel.draft.as_mut().unwrap(), i)
                    .keys()
                    .nth(j)
                    .cloned()
                    .unwrap();
                let input = values_mut(panel.draft.as_mut().unwrap(), i)[&id].clone();
                let value = match input {
                    Input::Literal { value } => value,
                    _ => serde_json::Value::Null,
                };
                panel.choices = vec![
                    (
                        mochi_i18n::text("app.automation.input_literal").into(),
                        Change::Input(i, id.clone(), Input::Literal { value }),
                    ),
                    (
                        mochi_i18n::text("app.automation.input_clear").into(),
                        Change::Input(
                            i,
                            id.clone(),
                            Input::Literal {
                                value: serde_json::Value::Null,
                            },
                        ),
                    ),
                    (
                        mochi_i18n::text("app.automation.input_now").into(),
                        Change::Input(i, id.clone(), Input::Now),
                    ),
                    (
                        mochi_i18n::text("app.automation.input_record_id").into(),
                        Change::Input(i, id.clone(), Input::RecordId),
                    ),
                ];
                if let Some(field) = panel.target(i).fields.iter().find(|f| f.id == id).cloned() {
                    for option in field.options {
                        let value = if field.field_type == model::FieldType::MultiSelect {
                            serde_json::json!([option.id])
                        } else {
                            serde_json::json!(option.id)
                        };
                        panel.choices.push((
                            mochi_i18n::message(
                                "app.automation.option_label",
                                &[("label", option.label.clone())],
                            ),
                            Change::Input(i, id.clone(), Input::Literal { value }),
                        ));
                    }
                }
                let fields: Vec<_> = panel
                    .table()
                    .fields
                    .iter()
                    .map(|f| {
                        (
                            mochi_i18n::message(
                                "app.automation.reference_field",
                                &[("field", f.name.clone())],
                            ),
                            Change::Input(
                                i,
                                id.clone(),
                                Input::Field {
                                    field_id: f.id.clone(),
                                },
                            ),
                        )
                    })
                    .collect();
                panel.choices.extend(fields);
                panel.scroll = 0.0;
            }
            Hit::RemoveValue(i, j) => {
                let values = values_mut(panel.draft.as_mut().unwrap(), i);
                if let Some(id) = values.keys().nth(j).cloned() {
                    values.remove(&id);
                }
                panel.edit_changed();
            }
            Hit::PickRecord => {
                let r = panel.draft.as_ref().unwrap();
                let mut view = panel.view().clone();
                view.filters.extend(r.conditions.clone());
                panel.choices = model::get_view_records(panel.table(), &view, "")
                    .into_iter()
                    .take(200)
                    .map(|r| (record_label(panel.table(), r), Change::Record(r.id.clone())))
                    .collect();
                panel.scroll = 0.0;
                if panel.choices.is_empty() {
                    panel.message =
                        vec![mochi_i18n::text("app.automation.no_matching_records").into()];
                }
            }
            Hit::Choice(i) => {
                let change = panel.choices[i].1.clone();
                let edit_literal =
                    i == 0 && matches!(&change, Change::Input(_, _, Input::Literal { .. }));
                panel.choices.clear();
                panel.scroll = 0.0;
                panel.edit_changed();
                match change {
                    Change::Trigger(t) => panel.draft.as_mut().unwrap().trigger = t,
                    Change::Watch(id) => {
                        if let Trigger::RecordUpdated { field_ids } =
                            &mut panel.draft.as_mut().unwrap().trigger
                        {
                            if field_ids.contains(&id) {
                                field_ids.retain(|x| x != &id);
                            } else {
                                field_ids.push(id);
                            }
                        }
                    }
                    Change::ConditionField(i, id) => {
                        panel.draft.as_mut().unwrap().conditions[i].field_id = id
                    }
                    Change::ConditionValue(i, value) => {
                        panel.draft.as_mut().unwrap().conditions[i].value = Some(value)
                    }
                    Change::Operator(i, o) => {
                        let c = &mut panel.draft.as_mut().unwrap().conditions[i];
                        c.operator = o;
                        if c.value.is_none() {
                            c.value = Some(serde_json::Value::Null);
                        }
                    }
                    Change::ActionType(i, target) => {
                        panel.draft.as_mut().unwrap().actions[i] = match target {
                            Some(table_id) => Action::CreateRecord {
                                table_id,
                                values: BTreeMap::new(),
                            },
                            None => Action::UpdateRecord {
                                values: BTreeMap::new(),
                            },
                        };
                    }
                    Change::NotifyAction(i) => {
                        panel.draft.as_mut().unwrap().actions[i] = Action::Notify {
                            message: mochi_i18n::text("app.automation.notify_default").into(),
                        };
                    }
                    Change::AddValue(i, id) => {
                        values_mut(panel.draft.as_mut().unwrap(), i)
                            .entry(id)
                            .or_insert(Input::Literal {
                                value: serde_json::Value::Null,
                            });
                    }
                    Change::Input(i, id, input) => {
                        if edit_literal {
                            let value = match input {
                                Input::Literal { value } => value,
                                _ => unreachable!(),
                            };
                            text = Some((
                                TextEdit::Value(i, id),
                                mochi_i18n::text("app.automation.field_value_title").into(),
                                Some(display_value(&value)),
                                mochi_i18n::text("app.automation.field_value_description").into(),
                            ));
                        } else {
                            values_mut(panel.draft.as_mut().unwrap(), i).insert(id, input);
                        }
                    }
                    Change::Record(id) => panel.record = Some(id),
                }
            }
            Hit::CancelChoice => {
                panel.choices.clear();
                panel.scroll = 0.0;
            }
            Hit::Test => {
                let result = panel
                    .record
                    .as_ref()
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "{}",
                            mochi_i18n::text("app.automation.test_record_required")
                        )
                    })
                    .and_then(|id| {
                        engine::preview(
                            &panel.document,
                            &panel.table_id,
                            &panel.view_id,
                            panel.draft.as_ref().unwrap(),
                            std::slice::from_ref(id),
                            engine::now_ms(),
                        )
                    });
                match result {
                    Ok((doc, report)) => {
                        panel.message = vec![mochi_i18n::message(
                            "app.automation.preview_success",
                            &[
                                ("updates", report.updates.to_string()),
                                ("creates", report.creates.to_string()),
                            ],
                        )];
                        for table in &doc.tables {
                            let old = panel
                                .document
                                .tables
                                .iter()
                                .find(|t| t.id == table.id)
                                .unwrap();
                            for r in &table.records {
                                let before = old.records.iter().find(|x| x.id == r.id);
                                if before.is_none_or(|x| x.values != r.values) {
                                    for field in &table.fields {
                                        let after = r
                                            .values
                                            .get(&field.id)
                                            .unwrap_or(&serde_json::Value::Null);
                                        if before.and_then(|r| r.values.get(&field.id))
                                            != Some(after)
                                        {
                                            panel.message.push(format!(
                                                "{} / {} → {}",
                                                table.name,
                                                field.name,
                                                model::format_cell_value(field, after)
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                        panel.preview = Some((doc, report));
                    }
                    Err(e) => {
                        panel.preview = None;
                        panel.message = vec![mochi_i18n::message(
                            "app.automation.preview_failed",
                            &[("error", e.to_string())],
                        )];
                    }
                }
            }
            Hit::Run => run = true,
            Hit::Save | Hit::Pause => save = Some(false),
            Hit::Enable => save = Some(true),
            Hit::Delete => {
                text = Some((
                    TextEdit::Delete,
                    mochi_i18n::text("app.automation.delete_title").into(),
                    None,
                    mochi_i18n::text("app.automation.delete_description").into(),
                ))
            }
            Hit::Logs => panel.logs = !panel.logs,
            Hit::Guide => {
                panel.message = vec![
                    mochi_i18n::text("app.automation.agent_guide.line_1").into(),
                    mochi_i18n::text("app.automation.agent_guide.line_2").into(),
                    mochi_i18n::text("app.automation.agent_guide.line_3").into(),
                    mochi_i18n::text("app.automation.agent_guide.line_4").into(),
                ];
            }
        }
        self.automation.panel = Some(panel);
        if let Some((edit, title, value, desc)) = text {
            self.automation_text(edit, &title, value, &desc);
        }
        if let Some(enabled) = save {
            self.save_automation_rule(enabled);
        }
        if run {
            self.run_automation_preview();
        }
        self.invalidate_main();
    }

    pub(in crate::app) fn submit_automation_text(&mut self, edit: TextEdit) {
        let value = self
            .overlays.dialog
            .as_ref()
            .and_then(|d| d.field.as_ref())
            .map(|f| f.text().to_owned())
            .unwrap_or_default();
        let result = (|| -> anyhow::Result<()> {
            let panel = self.automation.panel.as_mut().context("自动化面板已关闭")?;
            match edit {
                TextEdit::NotifyMessage(i) => {
                    let length = value.trim().chars().count();
                    anyhow::ensure!(
                        (1..=engine::MAX_NOTIFY_CHARS).contains(&length),
                        "{}",
                        mochi_i18n::text("app.automation.validation.notify")
                    );
                    if let Some(Action::Notify { message }) =
                        panel.draft.as_mut().unwrap().actions.get_mut(i)
                    {
                        *message = value;
                    }
                }
                TextEdit::Name => {
                    anyhow::ensure!(
                        !value.trim().is_empty() && value.chars().count() <= 100,
                        "{}",
                        mochi_i18n::text("app.automation.validation.name")
                    );
                    panel.draft.as_mut().unwrap().name = value;
                }
                TextEdit::Minutes => {
                    let n: u32 = value.parse().map_err(|_| {
                        anyhow::anyhow!(
                            "{}",
                            mochi_i18n::text("app.automation.validation.integer_minutes")
                        )
                    })?;
                    anyhow::ensure!(
                        (1..=525600).contains(&n),
                        "{}",
                        mochi_i18n::text("app.automation.validation.minutes_range")
                    );
                    if let Trigger::Interval { minutes, .. } =
                        &mut panel.draft.as_mut().unwrap().trigger
                    {
                        *minutes = n;
                    }
                }
                TextEdit::StartAt => {
                    let n = mochi_core::jstime::try_parse_millis(&value)
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "{}",
                                mochi_i18n::text("app.automation.validation.iso_datetime")
                            )
                        })?;
                    anyhow::ensure!(
                        n >= 0,
                        "{}",
                        mochi_i18n::text("app.automation.validation.date_minimum")
                    );
                    if let Trigger::Interval { start_at, .. } =
                        &mut panel.draft.as_mut().unwrap().trigger
                    {
                        *start_at = n as u64;
                    }
                }
                TextEdit::Condition(i) => {
                    let field = &panel.draft.as_ref().unwrap().conditions[i].field_id;
                    let kind = panel
                        .table()
                        .fields
                        .iter()
                        .find(|f| &f.id == field)
                        .map(|f| f.field_type);
                    let parsed = parse_value(&value, kind)?;
                    panel.draft.as_mut().unwrap().conditions[i].value = Some(parsed);
                }
                TextEdit::Value(i, id) => {
                    let kind = panel
                        .target(i)
                        .fields
                        .iter()
                        .find(|f| f.id == id)
                        .map(|f| f.field_type);
                    let parsed = parse_value(&value, kind)?;
                    values_mut(panel.draft.as_mut().unwrap(), i)
                        .insert(id, Input::Literal { value: parsed });
                }
                TextEdit::Delete => {
                    let id = panel.draft.as_ref().unwrap().id.clone();
                    let mut doc = panel.document.clone();
                    engine::remove(&mut doc, &panel.table_id, &panel.view_id, &id)?;
                    let path = panel.path.clone();
                    let original = panel.original.clone();
                    let content = model::serialize_base_document(&doc)?;
                    self.persist_automation(&path, &original, &content, &doc)?;
                    let panel = self.automation.panel.as_mut().unwrap();
                    panel.document = doc;
                    panel.original = content;
                    panel.draft = None;
                    panel.initial_draft = None;
                    panel.scroll = 0.0;
                    self.automation.cache.remove(&path);
                }
                TextEdit::Discard(close) => {
                    if close {
                        self.automation.panel = None;
                    } else {
                        panel.draft = None;
                        panel.initial_draft = None;
                        panel.scroll = 0.0;
                    }
                }
            }
            if let Some(panel) = self.automation.panel.as_mut() {
                panel.edit_changed();
            }
            Ok(())
        })();
        match result {
            Ok(()) => self.close_dialog(),
            Err(e) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = e.to_string();
                }
            }
        }
        self.invalidate_main();
    }
    fn save_automation_rule(&mut self, enabled: bool) {
        let result = (|| -> anyhow::Result<()> {
            let p = self.automation.panel.as_ref().context("面板已关闭")?;
            let path = p.path.clone();
            let table = p.table_id.clone();
            let view = p.view_id.clone();
            let original = p.original.clone();
            let mut rule = p.draft.clone().context("未选择自动化")?;
            rule.enabled = enabled;
            let mut doc = p.document.clone();
            engine::put(&mut doc, &table, &view, rule.clone())?;
            let (t, v) = engine::scope(&doc, &table, &view)?;
            let sig = engine::signature(&doc, t, v, &rule);
            let content = model::serialize_base_document(&doc)?;
            // 先更新本地授权记录，再写回文档（即使文档写入失败，旧规则也不会被误触发）
            let mut all = grants(&self.settings);
            let key = grant_key(&path, &table, &view, &rule.id);
            if enabled {
                all.insert(
                    key,
                    Grant {
                        path: path.clone(),
                        table_id: table.clone(),
                        view_id: view.clone(),
                        rule_id: rule.id.clone(),
                        signature: sig,
                    },
                );
            } else {
                all.remove(&key);
            }
            self.settings.set(GRANTS_KEY, &serde_json::to_string(&all)?);
            self.settings.flush()?;
            self.persist_automation(&path, &original, &content, &doc)?;
            let baseline = engine::snapshot(&doc, &authorized(&all, &path));
            self.automation.cache.insert(
                path.clone(),
                Cache {
                    stamp: None,
                    next_due: 0,
                    snapshot: baseline,
                    consent: authorized(&all, &path),
                },
            );
            let p = self.automation.panel.as_mut().unwrap();
            p.document = doc;
            p.original = content;
            p.granted = authorized(&all, &path);
            p.draft = Some(rule);
            p.initial_draft = p.draft.clone();
            p.preview = None;
            p.message = vec![if enabled {
                mochi_i18n::text("app.automation.saved_enabled").into()
            } else {
                mochi_i18n::text("app.automation.saved_paused").into()
            }];
            Ok(())
        })();
        if let Err(e) = result {
            if let Some(p) = self.automation.panel.as_mut() {
                p.message = vec![mochi_i18n::message(
                    "app.automation.save_failed",
                    &[("error", e.to_string())],
                )];
            }
        }
    }
    fn run_automation_preview(&mut self) {
        let result = (|| -> anyhow::Result<()> {
            let p = self.automation.panel.as_ref().context("面板已关闭")?;
            anyhow::ensure!(
                p.preview.is_some(),
                "{}",
                mochi_i18n::text("app.automation.preview_required")
            );
            let path = p.path.clone();
            let original = p.original.clone();
            let (planned, report) = p
                .preview
                .clone()
                .context(mochi_i18n::text("app.automation.preview_required"))?;
            let doc = engine::finish_preview(planned, &report)?;
            let content = model::serialize_base_document(&doc)?;
            self.persist_automation(&path, &original, &content, &doc)?;
            self.publish_automation_notifications(&original, &doc);
            let p = self.automation.panel.as_mut().unwrap();
            p.document = doc;
            p.original = content;
            p.preview = None;
            p.message = vec![mochi_i18n::message(
                "app.automation.run_success",
                &[
                    ("updates", report.updates.to_string()),
                    ("creates", report.creates.to_string()),
                ],
            )];
            self.automation.cache.remove(&path);
            Ok(())
        })();
        if let Err(e) = result {
            if let Some(p) = self.automation.panel.as_mut() {
                p.preview = None;
                p.message = vec![mochi_i18n::message(
                    "app.automation.run_failed",
                    &[("error", e.to_string())],
                )];
            }
        }
    }
}

/// 按行类型绘制面板中的每一行（表单项、操作链接、规则卡片等）。
fn paint_row(
    list: &mut crate::ui::draw::DrawList,
    r: Rect,
    row: &Row,
    hovered: bool,
    p: &theme::Palette,
) {
    use crate::ui::{draw::Align, text};
    const SUCCESS: u32 = 0x22A06B;
    match row.look() {
        Look::Section => {
            let (title, subtitle) = split_label(&row.label);
            let title = if title.is_empty() { subtitle } else { title };
            list.text_run(
                Rect::new(r.left, r.top + 12.0, r.right, r.top + 32.0),
                title,
                TextStyle::Label,
                p.foreground,
                Align::Leading,
                text::Emphasis::Bold,
            );
            if title != subtitle {
                let left = r.left + text::measure(title, TextStyle::Label) + 16.0;
                list.text(
                    Rect::new(left, r.top + 12.0, r.right, r.top + 32.0),
                    text::ellipsize(subtitle, TextStyle::Caption, (r.right - left).max(0.0)),
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }
        Look::Note => list.text(
            r,
            text::ellipsize(&row.label, TextStyle::Caption, r.width()),
            TextStyle::Caption,
            p.muted,
        ),
        Look::Run => {
            let ok = row.outcome == Some(true);
            list.rounded_rect(
                Rect::new(r.left + 2.0, r.top + 9.0, r.left + 10.0, r.top + 17.0),
                4.0,
                if ok { SUCCESS } else { p.danger },
            );
            list.text(
                Rect::new(r.left + 18.0, r.top, r.right, r.bottom),
                text::ellipsize(&row.label, TextStyle::Caption, r.width() - 18.0),
                TextStyle::Caption,
                p.foreground,
            );
        }
        Look::Back => {
            if hovered {
                list.rounded_rect(r, 7.0, p.surface_muted);
            }
            list.text(
                Rect::new(r.left + 6.0, r.top, r.right, r.bottom),
                row.label.clone(),
                TextStyle::Label,
                p.accent_text(),
            );
        }
        Look::Add => {
            if hovered {
                list.rounded_rect(r, 7.0, p.surface_muted);
            }
            list.rounded_border(r, 7.0, theme::mix(p.border, p.surface, 0.4));
            list.text(
                Rect::new(r.left + 14.0, r.top, r.right - 14.0, r.bottom),
                text::ellipsize(&row.label, TextStyle::Label, r.width() - 28.0),
                TextStyle::Label,
                p.accent_text(),
            );
        }
        Look::Remove => {
            list.text_aligned(
                r,
                row.label.clone(),
                TextStyle::Caption,
                if hovered { p.danger } else { p.muted },
                Align::Center,
            );
        }
        Look::Field => {
            list.rounded_rect(
                r,
                7.0,
                if hovered {
                    p.surface_muted
                } else {
                    p.background
                },
            );
            list.rounded_border(r, 7.0, p.border);
            let (label, value) = split_label(&row.label);
            let label_width = if label.is_empty() {
                0.0
            } else {
                (text::measure(label, TextStyle::Caption) + 24.0).max(96.0)
            };
            if !label.is_empty() {
                list.text(
                    Rect::new(r.left + 14.0, r.top, r.left + 14.0 + label_width, r.bottom),
                    label.to_owned(),
                    TextStyle::Caption,
                    p.muted,
                );
            }
            let left = r.left + 14.0 + label_width;
            list.text(
                Rect::new(left, r.top, r.right - 34.0, r.bottom),
                text::ellipsize(value, TextStyle::Label, (r.right - 34.0 - left).max(0.0)),
                TextStyle::Label,
                p.foreground,
            );
            list.icon_centered(
                Rect::new(r.right - 30.0, r.top, r.right - 10.0, r.bottom),
                Icon::CHEVRON_RIGHT,
                14.0,
                p.muted,
            );
        }
        Look::Rule => {
            list.rounded_rect(
                r,
                9.0,
                if hovered {
                    p.surface_muted
                } else {
                    p.background
                },
            );
            list.rounded_border(r, 9.0, p.border);
            let mut parts = row.label.split("    ·    ");
            let name = parts.next().unwrap_or_default();
            let status = parts.next().unwrap_or_default();
            let trigger = parts.next().unwrap_or_default();
            let badge_width = text::measure(status, TextStyle::Caption) + 16.0;
            let badge = Rect::new(
                r.right - 14.0 - badge_width,
                r.top + 10.0,
                r.right - 14.0,
                r.top + 30.0,
            );
            let enabled = status == mochi_i18n::text("app.automation.status.enabled");
            list.rounded_rect(
                badge,
                10.0,
                if enabled {
                    theme::mix(SUCCESS, p.background, 0.16)
                } else {
                    p.surface_muted
                },
            );
            list.text_aligned(
                badge,
                status.to_owned(),
                TextStyle::Caption,
                if enabled { SUCCESS } else { p.muted },
                Align::Center,
            );
            list.text_run(
                Rect::new(r.left + 14.0, r.top + 8.0, badge.left - 10.0, r.top + 32.0),
                text::ellipsize(name, TextStyle::Label, (badge.left - r.left - 24.0).max(0.0)),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
                text::Emphasis::Bold,
            );
            let detail = match &row.detail {
                Some(detail) => format!("{trigger} · {detail}"),
                None => trigger.to_owned(),
            };
            list.text(
                Rect::new(r.left + 14.0, r.top + 32.0, r.right - 14.0, r.bottom - 6.0),
                text::ellipsize(&detail, TextStyle::Caption, r.width() - 28.0),
                TextStyle::Caption,
                p.muted,
            );
        }
        Look::Primary | Look::Button => {
            workspace_ui::button(
                list,
                r,
                &text::ellipsize(&row.label, TextStyle::Label, (r.width() - 24.0).max(0.0)),
                None,
                row.look() == Look::Primary,
                hovered,
                p,
            );
        }
    }
}
