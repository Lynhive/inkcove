//! 可滚动的原生规则编辑器；输入文本时复用应用中支持 IME 的对话框。
use super::*;
use crate::ui::{draw::TextStyle, workspace_ui};
use engine::{Action, Input, Rule, Trigger};
use model::{BaseFilter, FilterOperator};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum TextEdit {
    Name,
    Minutes,
    StartAt,
    Condition(usize),
    Value(usize, String),
    NotifyMessage(usize),
    Delete,
    Discard(bool),
}
#[derive(Debug, Clone, PartialEq)]
enum Change {
    Trigger(Trigger),
    Watch(String),
    ConditionField(usize, String),
    Operator(usize, FilterOperator),
    ConditionValue(usize, serde_json::Value),
    ActionType(usize, Option<String>),
    NotifyAction(usize),
    AddValue(usize, String),
    Input(usize, String, Input),
    Record(String),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Close,
    Back,
    New,
    Rule(usize),
    Name,
    Trigger,
    Watch,
    Minutes,
    StartAt,
    AddCondition,
    ConditionField(usize),
    Operator(usize),
    ConditionValue(usize),
    RemoveCondition(usize),
    AddAction,
    ActionType(usize),
    NotifyMessage(usize),
    AddValue(usize),
    Value(usize, usize),
    RemoveValue(usize, usize),
    RemoveAction(usize),
    PickRecord,
    Test,
    Run,
    Save,
    Enable,
    Pause,
    Delete,
    Logs,
    Choice(usize),
    CancelChoice,
    Guide,
}
pub(in crate::app) struct Panel {
    pub path: PathBuf,
    original: String,
    document: model::BaseDocument,
    table_id: String,
    view_id: String,
    draft: Option<Rule>,
    initial_draft: Option<Rule>,
    choices: Vec<(String, Change)>,
    record: Option<String>,
    preview: Option<(model::BaseDocument, engine::Run)>,
    message: Vec<String>,
    logs: bool,
    scroll: f32,
    focused: Option<usize>,
    hover: Option<Hit>,
    granted: BTreeSet<String>,
}
#[derive(Clone)]
struct Row {
    label: String,
    hit: Option<Hit>,
    primary: bool,
    /// 分步标题（条件、动作、验证）。
    section: bool,
    /// 规则卡片的第二行：最近一次运行。
    detail: Option<String>,
    /// 运行记录：Some(true) 成功，Some(false) 失败。
    outcome: Option<bool>,
}
fn row(label: impl Into<String>, hit: Hit) -> Row {
    Row {
        label: label.into(),
        hit: Some(hit),
        primary: false,
        section: false,
        detail: None,
        outcome: None,
    }
}
fn note(label: impl Into<String>) -> Row {
    Row {
        label: label.into(),
        hit: None,
        primary: false,
        section: false,
        detail: None,
        outcome: None,
    }
}
fn section(label: impl Into<String>) -> Row {
    Row {
        section: true,
        ..note(label)
    }
}

/// 行的外观：表单行左右分列，增删操作是轻量链接，规则是卡片。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Back,
    Section,
    Note,
    Field,
    Add,
    Remove,
    Rule,
    Run,
    Primary,
    Button,
}

impl Row {
    fn look(&self) -> Look {
        if self.section {
            return Look::Section;
        }
        if self.outcome.is_some() {
            return Look::Run;
        }
        if self.primary {
            return Look::Primary;
        }
        match self.hit {
            None => Look::Note,
            Some(Hit::Back | Hit::CancelChoice) => Look::Back,
            Some(Hit::Rule(_)) => Look::Rule,
            Some(Hit::New | Hit::AddCondition | Hit::AddAction | Hit::AddValue(_)) => Look::Add,
            Some(Hit::RemoveCondition(_) | Hit::RemoveAction(_) | Hit::RemoveValue(..)) => {
                Look::Remove
            }
            Some(
                Hit::Name
                | Hit::Trigger
                | Hit::Watch
                | Hit::Minutes
                | Hit::StartAt
                | Hit::ConditionField(_)
                | Hit::Operator(_)
                | Hit::ConditionValue(_)
                | Hit::ActionType(_)
                | Hit::NotifyMessage(_)
                | Hit::Value(..)
                | Hit::PickRecord
                | Hit::Choice(_),
            ) => Look::Field,
            Some(_) => Look::Button,
        }
    }
    fn height(&self) -> f32 {
        match self.look() {
            Look::Section => 44.0,
            Look::Rule => 60.0,
            Look::Remove | Look::Back => 28.0,
            Look::Note | Look::Run => 26.0,
            _ => 38.0,
        }
    }
}

/// 按四个空格把「标签    值」拆开；没有分隔符时整段作为值。
fn split_label(label: &str) -> (&str, &str) {
    match label.split_once("    ") {
        Some((name, value)) => (name.trim(), value.trim()),
        None => ("", label.trim()),
    }
}
struct Layout {
    area: Rect,
    body: Rect,
    close: Rect,
    rows: Vec<(Rect, Row)>,
    max_scroll: f32,
}

impl Panel {
    fn table(&self) -> &model::BaseTable {
        engine::scope(&self.document, &self.table_id, &self.view_id)
            .unwrap()
            .0
    }
    fn view(&self) -> &model::BaseView {
        engine::scope(&self.document, &self.table_id, &self.view_id)
            .unwrap()
            .1
    }
    fn target(&self, index: usize) -> &model::BaseTable {
        match &self.draft.as_ref().unwrap().actions[index] {
            Action::CreateRecord { table_id, .. } => self
                .document
                .tables
                .iter()
                .find(|t| &t.id == table_id)
                .unwrap_or(self.table()),
            _ => self.table(),
        }
    }
    fn changed(&self) -> bool {
        self.draft != self.initial_draft
    }
    fn edit_changed(&mut self) {
        self.preview = None;
        self.message.clear();
        self.logs = false;
    }
    fn rows(&self) -> Vec<Row> {
        if !self.choices.is_empty() {
            let mut rows = vec![row(
                mochi_i18n::text("app.automation.back_config"),
                Hit::CancelChoice,
            )];
            rows.extend(
                self.choices
                    .iter()
                    .enumerate()
                    .map(|(i, (label, _))| row(label.clone(), Hit::Choice(i))),
            );
            return rows;
        }
        let mut rows = vec![];
        if let Some(rule) = &self.draft {
            rows.push(row(mochi_i18n::text("app.automation.all_rules"), Hit::Back));
            rows.push(row(
                mochi_i18n::message("app.automation.rule_name", &[("name", rule.name.clone())]),
                Hit::Name,
            ));
            rows.push(row(
                mochi_i18n::message(
                    "app.automation.trigger_row",
                    &[("trigger", trigger_label(&rule.trigger).to_owned())],
                ),
                Hit::Trigger,
            ));
            if let Trigger::RecordUpdated { field_ids } = &rule.trigger {
                let labels = field_ids
                    .iter()
                    .map(|id| {
                        self.table()
                            .fields
                            .iter()
                            .find(|f| &f.id == id)
                            .map(|f| f.name.as_str())
                            .unwrap_or(id)
                    })
                    .collect::<Vec<_>>()
                    .join("、");
                rows.push(row(
                    mochi_i18n::message("app.automation.watch_fields", &[("fields", labels)]),
                    Hit::Watch,
                ));
            }
            if let Trigger::Interval { minutes, start_at } = &rule.trigger {
                rows.push(row(
                    mochi_i18n::message(
                        "app.automation.interval",
                        &[("minutes", minutes.to_string())],
                    ),
                    Hit::Minutes,
                ));
                rows.push(row(
                    mochi_i18n::message(
                        "app.automation.start_time",
                        &[("time", time_label(*start_at))],
                    ),
                    Hit::StartAt,
                ));
            }
            rows.push(section(mochi_i18n::text(
                "app.automation.section_conditions",
            )));
            for (i, condition) in rule.conditions.iter().enumerate() {
                let field = self
                    .table()
                    .fields
                    .iter()
                    .find(|f| f.id == condition.field_id);
                rows.push(row(
                    mochi_i18n::message(
                        "app.automation.condition_field",
                        &[
                            ("index", (i + 1).to_string()),
                            (
                                "field",
                                field
                                    .map(|f| f.name.as_str())
                                    .unwrap_or_else(|| {
                                        mochi_i18n::text("app.automation.field_deleted")
                                    })
                                    .to_owned(),
                            ),
                        ],
                    ),
                    Hit::ConditionField(i),
                ));
                rows.push(row(
                    mochi_i18n::message(
                        "app.automation.operator",
                        &[("operator", operator_label(condition.operator).to_owned())],
                    ),
                    Hit::Operator(i),
                ));
                if !matches!(
                    condition.operator,
                    FilterOperator::IsEmpty | FilterOperator::IsNotEmpty
                ) {
                    let value = condition.value.as_ref().unwrap_or(&serde_json::Value::Null);
                    rows.push(row(
                        mochi_i18n::message(
                            "app.automation.compare_value",
                            &[(
                                "value",
                                field
                                    .map(|f| model::format_cell_value(f, value))
                                    .unwrap_or_default(),
                            )],
                        ),
                        Hit::ConditionValue(i),
                    ));
                }
                rows.push(row(
                    mochi_i18n::text("app.automation.remove_condition"),
                    Hit::RemoveCondition(i),
                ));
            }
            rows.push(row(
                mochi_i18n::text("app.automation.add_condition"),
                Hit::AddCondition,
            ));
            rows.push(section(mochi_i18n::text("app.automation.section_actions")));
            for (i, action) in rule.actions.iter().enumerate() {
                if let Action::Notify { message } = action {
                    rows.push(row(
                        mochi_i18n::message(
                            "app.automation.action_row",
                            &[
                                ("index", (i + 1).to_string()),
                                (
                                    "action",
                                    mochi_i18n::text("app.automation.action_notify").to_owned(),
                                ),
                            ],
                        ),
                        Hit::ActionType(i),
                    ));
                    rows.push(row(
                        mochi_i18n::message(
                            "app.automation.notify_message",
                            &[("message", message.clone())],
                        ),
                        Hit::NotifyMessage(i),
                    ));
                    rows.push(row(
                        mochi_i18n::text("app.automation.remove_action"),
                        Hit::RemoveAction(i),
                    ));
                    continue;
                }
                let (label, values) = match action {
                    Action::UpdateRecord { values } => (
                        mochi_i18n::text("app.automation.update_trigger_record").to_owned(),
                        values,
                    ),
                    Action::CreateRecord { values, .. } => (
                        mochi_i18n::message(
                            "app.automation.create_record_in",
                            &[("table", self.target(i).name.clone())],
                        ),
                        values,
                    ),
                    Action::Notify { .. } => unreachable!("handled above"),
                };
                rows.push(row(
                    mochi_i18n::message(
                        "app.automation.action_row",
                        &[("index", (i + 1).to_string()), ("action", label)],
                    ),
                    Hit::ActionType(i),
                ));
                for (j, (id, input)) in values.iter().enumerate() {
                    let field = self.target(i).fields.iter().find(|f| &f.id == id);
                    let label = match input {
                        Input::Literal { value } => field
                            .map(|f| model::format_cell_value(f, value))
                            .unwrap_or_else(|| value.to_string()),
                        Input::Field { field_id } => mochi_i18n::message(
                            "app.automation.reference_field",
                            &[(
                                "field",
                                self.table()
                                    .fields
                                    .iter()
                                    .find(|f| &f.id == field_id)
                                    .map(|f| f.name.as_str())
                                    .unwrap_or(field_id)
                                    .to_owned(),
                            )],
                        ),
                        Input::Now => mochi_i18n::text("app.automation.input_now").into(),
                        Input::RecordId => {
                            mochi_i18n::text("app.automation.input_record_id").into()
                        }
                    };
                    rows.push(row(
                        mochi_i18n::message(
                            "app.automation.field_assignment",
                            &[
                                (
                                    "field",
                                    field.map(|f| f.name.as_str()).unwrap_or(id).to_owned(),
                                ),
                                (
                                    "value",
                                    if label.is_empty() {
                                        mochi_i18n::text("app.automation.empty_value").to_owned()
                                    } else {
                                        label
                                    },
                                ),
                            ],
                        ),
                        Hit::Value(i, j),
                    ));
                    rows.push(row(
                        mochi_i18n::text("app.automation.remove_field_assignment"),
                        Hit::RemoveValue(i, j),
                    ));
                }
                rows.push(row(
                    mochi_i18n::text("app.automation.set_write_field"),
                    Hit::AddValue(i),
                ));
                rows.push(row(
                    mochi_i18n::text("app.automation.remove_action"),
                    Hit::RemoveAction(i),
                ));
            }
            rows.push(row(
                mochi_i18n::text("app.automation.add_action"),
                Hit::AddAction,
            ));
            rows.push(section(mochi_i18n::text("app.automation.section_verify")));
            let selected = self
                .record
                .as_ref()
                .and_then(|id| self.table().records.iter().find(|r| &r.id == id));
            let label = selected
                .map(|r| record_label(self.table(), r))
                .unwrap_or_else(|| {
                    mochi_i18n::text("app.automation.choose_test_record").to_owned()
                });
            rows.push(row(label, Hit::PickRecord));
            rows.push(row(
                mochi_i18n::text("app.automation.preview_run"),
                Hit::Test,
            ));
            if self.preview.is_some() {
                rows.push(row(
                    mochi_i18n::text("app.automation.confirm_preview_run"),
                    Hit::Run,
                ));
            }
            rows.extend(self.message.iter().cloned().map(note));
            rows.push(row(
                mochi_i18n::text("app.automation.save_draft"),
                Hit::Save,
            ));
            let mut enable = row(mochi_i18n::text("app.automation.save_enable"), Hit::Enable);
            enable.primary = true;
            rows.push(enable);
            rows.push(note(mochi_i18n::text("app.automation.enable_note")));
            if rule.enabled {
                rows.push(row(mochi_i18n::text("app.automation.pause"), Hit::Pause));
            }
            if engine::rules(self.view())
                .unwrap_or_default()
                .iter()
                .any(|r| r.id == rule.id)
            {
                rows.push(row(mochi_i18n::text("app.automation.delete"), Hit::Delete));
            }
        } else {
            rows.push(row(mochi_i18n::text("app.automation.new"), Hit::New));
            match engine::rules(self.view()) {
                Ok(rules) => {
                    if rules.is_empty() {
                        rows.push(note(mochi_i18n::text("app.automation.empty")));
                    }
                    for (i, rule) in rules.iter().enumerate() {
                        let status = if !rule.enabled {
                            mochi_i18n::text("app.automation.status.draft_paused")
                        } else if self.granted.contains(&engine::signature(
                            &self.document,
                            self.table(),
                            self.view(),
                            rule,
                        )) {
                            mochi_i18n::text("app.automation.status.enabled")
                        } else {
                            mochi_i18n::text("app.automation.status.confirm_enable")
                        };
                        let mut card = row(
                            mochi_i18n::message(
                                "app.automation.rule_row",
                                &[
                                    ("name", rule.name.clone()),
                                    ("status", status.to_owned()),
                                    ("trigger", trigger_label(&rule.trigger).to_owned()),
                                ],
                            ),
                            Hit::Rule(i),
                        );
                        let last = engine::runtime(&self.document)
                            .runs
                            .iter()
                            .rev()
                            .find(|run| {
                                run.rule_id == rule.id
                                    && run.table_id == self.table_id
                                    && run.view_id == self.view_id
                            })
                            .map(|run| {
                                mochi_i18n::message(
                                    "app.automation.last_run",
                                    &[
                                        ("time", time_label(run.at)),
                                        (
                                            "status",
                                            mochi_i18n::text(if run.error.is_some() {
                                                "app.automation.status.failed_paused"
                                            } else {
                                                "app.automation.status.success"
                                            })
                                            .to_owned(),
                                        ),
                                    ],
                                )
                            });
                        card.detail = Some(last.unwrap_or_else(|| {
                            mochi_i18n::text("app.automation.never_run").to_owned()
                        }));
                        rows.push(card);
                    }
                }
                Err(e) => rows.push(note(mochi_i18n::message(
                    "app.automation.config_error",
                    &[("error", e.to_string())],
                ))),
            }
            rows.extend(self.message.iter().cloned().map(note));
        }
        rows.push(row(
            if self.logs {
                mochi_i18n::text("app.automation.hide_logs")
            } else {
                mochi_i18n::text("app.automation.show_logs")
            },
            Hit::Logs,
        ));
        if self.logs {
            let state = engine::runtime(&self.document);
            let runs: Vec<_> = state
                .runs
                .iter()
                .rev()
                .filter(|r| {
                    r.table_id == self.table_id
                        && r.view_id == self.view_id
                        && self.draft.as_ref().is_none_or(|d| d.id == r.rule_id)
                })
                .take(30)
                .collect();
            if runs.is_empty() {
                rows.push(note(mochi_i18n::text("app.automation.no_runs")));
            }
            for run in runs {
                let mut entry = note(mochi_i18n::message(
                    "app.automation.run_summary",
                    &[
                        ("time", time_label(run.at)),
                        (
                            "status",
                            mochi_i18n::text(if run.error.is_some() {
                                "app.automation.status.failed_paused"
                            } else {
                                "app.automation.status.success"
                            })
                            .to_owned(),
                        ),
                        ("updates", run.updates.to_string()),
                        ("creates", run.creates.to_string()),
                    ],
                ));
                entry.outcome = Some(run.error.is_none());
                rows.push(entry);
                for message in &run.notifications {
                    rows.push(note(mochi_i18n::message(
                        "app.automation.run_notification",
                        &[("message", message.clone())],
                    )));
                }
                if let Some(error) = &run.error {
                    rows.push(note(mochi_i18n::message(
                        "app.automation.run_error",
                        &[("error", error.clone())],
                    )));
                }
            }
        }
        rows.push(row(
            mochi_i18n::text("app.automation.agent_guide"),
            Hit::Guide,
        ));
        rows
    }
    fn layout(&self, viewport: Rect) -> Layout {
        let width = (viewport.width() - 24.0).clamp(0.0, 780.0);
        let height = (viewport.height() - 24.0).clamp(0.0, 840.0);
        let area = Rect::from_size(
            viewport.left + (viewport.width() - width) / 2.0,
            viewport.top + (viewport.height() - height) / 2.0,
            width,
            height,
        );
        let body = Rect::new(
            area.left + 18.0,
            area.top + 94.0,
            area.right - 18.0,
            area.bottom - 18.0,
        );
        let rows = self.rows();
        const GAP: f32 = 6.0;
        let total = rows.iter().map(|row| row.height() + GAP).sum::<f32>();
        let max_scroll = (total - body.height()).max(0.0);
        let mut y = body.top - self.scroll.clamp(0.0, max_scroll);
        let mut placed = Vec::with_capacity(rows.len());
        for row in rows {
            let height = row.height();
            let rect = match row.look() {
                // 移除链接靠右，只占文字宽度，避免误触整行。
                Look::Remove => {
                    let width = crate::ui::text::measure(&row.label, TextStyle::Caption) + 20.0;
                    Rect::new(body.right - width, y, body.right, y + height)
                }
                Look::Back => {
                    let width = crate::ui::text::measure(&row.label, TextStyle::Label) + 20.0;
                    Rect::new(body.left, y, body.left + width, y + height)
                }
                _ => Rect::from_size(body.left, y, body.width(), height),
            };
            placed.push((rect, row));
            y += height + GAP;
        }
        Layout {
            area,
            body,
            close: Rect::from_size(area.right - 50.0, area.top + 16.0, 32.0, 32.0),
            rows: placed,
            max_scroll,
        }
    }
    fn hit(&self, viewport: Rect, x: f32, y: f32) -> Option<Hit> {
        let layout = self.layout(viewport);
        if layout.close.contains(x, y) {
            return Some(Hit::Close);
        }
        if !layout.body.contains(x, y) {
            return None;
        }
        layout
            .rows
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .and_then(|(_, r)| r.hit)
    }
}

fn trigger_label(trigger: &Trigger) -> &'static str {
    match trigger {
        Trigger::Manual => mochi_i18n::text("app.automation.trigger.manual"),
        Trigger::RecordCreated => mochi_i18n::text("app.automation.trigger.record_created"),
        Trigger::RecordUpdated { .. } => mochi_i18n::text("app.automation.trigger.record_updated"),
        Trigger::EnterView => mochi_i18n::text("app.automation.trigger.enter_view"),
        Trigger::Interval { .. } => mochi_i18n::text("app.automation.trigger.interval"),
    }
}
fn operator_label(operator: FilterOperator) -> &'static str {
    match operator {
        FilterOperator::Contains => mochi_i18n::text("app.automation.operator.contains"),
        FilterOperator::Equals => mochi_i18n::text("app.automation.operator.equals"),
        FilterOperator::NotEquals => mochi_i18n::text("app.automation.operator.not_equals"),
        FilterOperator::IsEmpty => mochi_i18n::text("app.automation.operator.is_empty"),
        FilterOperator::IsNotEmpty => mochi_i18n::text("app.automation.operator.is_not_empty"),
    }
}
fn time_label(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        })
        .unwrap_or_else(|| ms.to_string())
}
fn record_label(table: &model::BaseTable, r: &model::BaseRecord) -> String {
    let title = table
        .fields
        .first()
        .map(|f| {
            model::format_cell_value(f, r.values.get(&f.id).unwrap_or(&serde_json::Value::Null))
        })
        .unwrap_or_default();
    format!(
        "{} · {}",
        if title.is_empty() {
            mochi_i18n::text("app.automation.untitled")
        } else {
            &title
        },
        r.id
    )
}
fn values_mut(rule: &mut Rule, index: usize) -> &mut BTreeMap<String, Input> {
    match &mut rule.actions[index] {
        Action::UpdateRecord { values } | Action::CreateRecord { values, .. } => values,
        // 通知动作没有字段赋值行，界面不会对它发出字段编辑。
        Action::Notify { .. } => unreachable!("notify actions have no field values"),
    }
}

include!("panel/actions.rs");

fn display_value(v: &serde_json::Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
fn parse_value(value: &str, kind: Option<model::FieldType>) -> anyhow::Result<serde_json::Value> {
    if matches!(
        kind,
        Some(
            model::FieldType::Text
                | model::FieldType::Url
                | model::FieldType::Date
                | model::FieldType::DateTime
                | model::FieldType::SingleSelect
        )
    ) {
        Ok(serde_json::Value::String(value.into()))
    } else {
        serde_json::from_str(value)
            .context(mochi_i18n::text("app.automation.validation.json_value"))
    }
}
