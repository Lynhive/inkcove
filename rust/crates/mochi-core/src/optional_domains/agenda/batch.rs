//! 批量操作：AI 工具、控制台、桌面卡片共用的一套 JSON 操作语言。
//!
//! ```json
//! [
//!   {"op": "create", "kind": "goal", "ref": "g", "title": "六级 550"},
//!   {"op": "create", "kind": "task", "ref": "t", "title": "刷真题", "goalId": "$g", "due": "2026-10-01"},
//!   {"op": "schedule", "taskId": "$t", "start": "2026-09-26T19:00", "end": "2026-09-26T20:30"}
//! ]
//! ```
//!
//! 字段名接受 camelCase 或 snake_case。任何字符串值 `"$ref"` 会替换成同一批里
//! 先前创建的记录 id。整批在一个 [`Editor`] 上顺序执行，任何一步失败整批作废。

use std::collections::{HashMap, HashSet};

use anyhow::{anyhow, bail, Context, Result};
use mochi_i18n::{message as msg, text as tr};
use serde_json::{json, Map, Value};

use super::model::*;
use super::ops::*;
use super::time;

/// 支持的操作名及一句话说明（写进工具描述）。
pub const OPS: &[(&str, &str)] = &[
    ("create", "kind=wish|goal|task|entry|routine|project|countdown，其余字段同记录字段；entry/routine 可设 scheduleType=standard|daily_life；countdown 需 targetDate，可设 repeat=once|monthly|yearly 与 pinned；可带 ref"),
    ("update", "id + fields：按字段修改，null 清空；状态/删除/归档用专门操作"),
    ("link", "id + parent：改上级（愿景←目标←任务，任务←时间块，任意←项目）；parent=null 解除"),
    ("status", "id + status；目标可带 resultNote，时间块可带 actualMinutes"),
    ("schedule", "taskId + start + end：为任务新增一个时间块，可带 ref"),
    ("move", "id + start + end：移动日程 / 时间块"),
    ("confirm", "key + status(done|skipped)：确认过去的时间块或重复安排的某一天（key 形如 rtn-…@2026-09-25）"),
    ("complete_block", "id：时间块已执行，同时完成任务"),
    ("cancel_blocks", "ids：取消这些未来的计划时间块（历史块不受影响）"),
    ("archive", "id + archived(默认 true)：只改默认可见性"),
    ("delete", "id，任务可带 cancelFutureBlocks：删除（事项进回收站，日程直接删除）"),
    ("delete_open_tasks", "scope=all 或 routineIds=[id...]：软删除选定范围内可见的未完成任务；不取消时间块"),
    ("restore", "id：从回收站恢复"),
    ("step", "id + action(add|toggle|remove) + title/stepId：任务步骤或目标达成标准"),
    ("settings", "fields：修改日程待办设置"),
];

/// 一步的执行结果。
#[derive(Debug, Clone, PartialEq)]
pub struct StepResult {
    pub op: String,
    pub id: Option<String>,
    /// 完成 / 删除任务后仍在未来的计划块，供调用方提示「保留还是取消」。
    pub future_blocks: Vec<String>,
    /// 批量清理操作影响的任务数。
    pub deleted_count: Option<usize>,
}

impl StepResult {
    pub fn to_json(&self) -> Value {
        let mut value = json!({ "op": self.op });
        if let Some(id) = &self.id {
            value["id"] = json!(id);
        }
        if !self.future_blocks.is_empty() {
            value["futureBlocks"] = json!(self.future_blocks);
        }
        if let Some(count) = self.deleted_count {
            value["deletedCount"] = json!(count);
        }
        value
    }
}

/// `dueAt` → `due_at`。
pub fn snake_case(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    for ch in key.chars() {
        if ch.is_ascii_uppercase() {
            out.push('_');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// 字段别名：让 AI 用惯的旧名字也能落到新模型上。
fn canonical_field(key: &str) -> String {
    let key = snake_case(key);
    match key.as_str() {
        "description" | "notes" => "note".into(),
        "due_at" | "deadline" => "due".into(),
        "start_at" => "start".into(),
        "end_at" => "end".into(),
        "duration" | "estimate" => "estimate_minutes".into(),
        "recurrence_rule" | "recurrence" => "rule".into(),
        "planned_date" | "plan_date" => "planned_for".into(),
        _ => key,
    }
}

fn normalize_object(value: &Value, refs: &HashMap<String, String>) -> Result<Map<String, Value>> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!(tr("core.agenda.batch.error.json_object_required")))?;
    let mut out = Map::new();
    for (key, value) in object {
        out.insert(canonical_field(key), resolve_refs(value, refs)?);
    }
    Ok(out)
}

fn resolve_refs(value: &Value, refs: &HashMap<String, String>) -> Result<Value> {
    Ok(match value {
        Value::String(s) if s.starts_with('$') && s.len() > 1 => {
            let name = &s[1..];
            Value::String(refs.get(name).cloned().ok_or_else(|| {
                anyhow!(msg(
                    "core.agenda.batch.error.undefined_reference",
                    &[("reference", s.clone())],
                ))
            })?)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| resolve_refs(v, refs))
                .collect::<Result<_>>()?,
        ),
        other => other.clone(),
    })
}

fn str_field<'v>(op: &'v Map<String, Value>, key: &str) -> Result<&'v str> {
    op.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow!(msg(
                "core.agenda.batch.error.required_field",
                &[("field", key.to_owned())],
            ))
        })
}

fn opt_str<'v>(op: &'v Map<String, Value>, key: &str) -> Option<&'v str> {
    op.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn use_field_alias(fields: &mut Map<String, Value>, alias: &str, field: &str) -> Result<()> {
    if let Some(value) = fields.remove(alias) {
        match fields.get(field) {
            Some(current) if *current != value => {
                bail!(
                    "{}",
                    msg(
                        "core.agenda.batch.error.conflicting_fields",
                        &[("alias", alias.to_owned()), ("field", field.to_owned())]
                    )
                );
            }
            Some(_) => {}
            None => {
                fields.insert(field.to_owned(), value);
            }
        }
    }
    Ok(())
}

fn normalize_schedule_dates(kind: Kind, fields: &mut Map<String, Value>) -> Result<()> {
    match kind {
        Kind::Goal => {
            use_field_alias(fields, "start", "start_date")?;
            use_field_alias(fields, "due", "target_date")?;
        }
        Kind::Countdown => use_field_alias(fields, "date", "target_date")?,
        _ => {}
    }
    Ok(())
}

fn draft<T: serde::de::DeserializeOwned>(op: &Map<String, Value>, kind: Kind) -> Result<T> {
    let mut fields = op.clone();
    for key in ["op", "kind", "ref", "type"] {
        fields.remove(key);
    }
    normalize_schedule_dates(kind, &mut fields)?;
    if kind == Kind::Goal {
        use_field_alias(&mut fields, "parent", "wish_id")?;
        use_field_alias(&mut fields, "parent_id", "wish_id")?;
    }
    // 优先级容忍中文与旧值。
    if let Some(p) = fields.get("priority").and_then(Value::as_str) {
        let wire = match p.trim() {
            "medium" | "中" => Priority::Normal,
            "高优先级" => Priority::High,
            other => Priority::from_wire(other).unwrap_or_default(),
        }
        .wire();
        fields.insert("priority".into(), json!(wire));
    }
    if let Some(r) = fields.get("repeat").and_then(Value::as_str) {
        if let Some(repeat) = CountdownRepeat::from_wire(r) {
            fields.insert("repeat".into(), json!(repeat.wire()));
        }
    }
    serde_json::from_value(Value::Object(fields))
        .context(tr("core.agenda.batch.error.invalid_fields"))
}

/// 在同一个 [`Editor`] 上执行整批操作。
pub fn run(editor: &mut Editor<'_>, operations: &[Value]) -> Result<Vec<StepResult>> {
    let mut refs: HashMap<String, String> = HashMap::new();
    let mut results = Vec::new();
    for (index, raw) in operations.iter().enumerate() {
        let op = normalize_object(raw, &refs).with_context(|| {
            msg(
                "core.agenda.batch.error.step_number",
                &[("index", (index + 1).to_string())],
            )
        })?;
        let result = run_one(editor, &op).with_context(|| {
            let name = op.get("op").and_then(Value::as_str).unwrap_or("?");
            msg(
                "core.agenda.batch.error.step_failed",
                &[
                    ("index", (index + 1).to_string()),
                    ("operation", name.to_owned()),
                ],
            )
        })?;
        if let (Some(name), Some(id)) = (opt_str(&op, "ref"), &result.id) {
            refs.insert(name.trim_start_matches('$').to_owned(), id.clone());
        }
        results.push(result);
    }
    Ok(results)
}

fn run_one(ed: &mut Editor<'_>, op: &Map<String, Value>) -> Result<StepResult> {
    let name = str_field(op, "op")?.to_owned();
    let mut result = StepResult {
        op: name.clone(),
        id: None,
        future_blocks: Vec::new(),
        deleted_count: None,
    };
    match name.as_str() {
        "create" => {
            let kind = opt_str(op, "kind")
                .or_else(|| opt_str(op, "type"))
                .and_then(Kind::from_wire)
                .ok_or_else(|| anyhow!(tr("core.agenda.batch.error.create_kind_required")))?;
            let id = match kind {
                Kind::Wish => ed.create_wish(draft(op, kind)?)?,
                Kind::Goal => ed.create_goal(draft(op, kind)?)?,
                Kind::Task => ed.create_task(draft(op, kind)?)?,
                Kind::Entry => ed.create_entry(draft(op, kind)?)?,
                Kind::Routine => ed.create_routine(draft(op, kind)?)?,
                Kind::Project => ed.create_project(draft(op, kind)?)?,
                Kind::Countdown => ed.create_countdown(draft(op, kind)?)?,
            };
            result.id = Some(id);
        }
        "update" => {
            let id = str_field(op, "id")?;
            let fields = op
                .get("fields")
                .or_else(|| op.get("set"))
                .or_else(|| op.get("updates"))
                .ok_or_else(|| anyhow!(tr("core.agenda.batch.error.update_fields_required")))?;
            let mut fields = normalize_object(fields, &HashMap::new())?;
            if let Some(kind) = Kind::of_id(id) {
                normalize_schedule_dates(kind, &mut fields)?;
            }
            ed.update(id, &fields)?;
            result.id = Some(id.to_owned());
        }
        "link" => {
            let id = str_field(op, "id")?;
            ed.link(
                id,
                opt_str(op, "parent").or_else(|| opt_str(op, "parent_id")),
            )?;
            result.id = Some(id.to_owned());
        }
        "status" => {
            let id = str_field(op, "id")?;
            let status = str_field(op, "status")?;
            let kind = Kind::of_id(id).ok_or_else(|| {
                anyhow!(msg(
                    "core.agenda.error.unknown_record_id",
                    &[("id", id.to_owned())],
                ))
            })?;
            let bad = || {
                anyhow!(
                    "{}",
                    mochi_i18n::message(
                        "core.agenda.error.kind.invalid_status",
                        &[
                            ("kind", kind.label().to_owned()),
                            ("status", status.to_owned()),
                        ],
                    )
                )
            };
            match kind {
                Kind::Wish => {
                    ed.set_wish_status(id, WishStatus::from_wire(status).ok_or_else(bad)?)?
                }
                Kind::Goal => ed.set_goal_status(
                    id,
                    GoalStatus::from_wire(status).ok_or_else(bad)?,
                    opt_str(op, "result_note"),
                )?,
                Kind::Task => {
                    let blocks =
                        ed.set_task_status(id, TaskStatus::from_wire(status).ok_or_else(bad)?)?;
                    if op.get("cancel_future_blocks").and_then(Value::as_bool) == Some(true) {
                        ed.cancel_future_entries(&blocks.entry_ids);
                    } else {
                        result.future_blocks = blocks.entry_ids;
                    }
                }
                Kind::Entry => ed.set_entry_status(
                    id,
                    EntryStatus::from_wire(status).ok_or_else(bad)?,
                    op.get("actual_minutes")
                        .and_then(Value::as_u64)
                        .map(|m| m as u32),
                )?,
                Kind::Routine => {
                    ed.set_routine_status(id, RoutineStatus::from_wire(status).ok_or_else(bad)?)?
                }
                Kind::Project => {
                    let status = ProjectStatus::from_wire(status).ok_or_else(bad)?;
                    let stamp = ed.clock.utc.clone();
                    let project = ed.data.project_mut(id).ok_or_else(|| {
                        anyhow!(msg(
                            "core.agenda.error.entity_not_found_id",
                            &[
                                ("kind", Kind::Project.label().to_owned()),
                                ("id", id.to_owned())
                            ],
                        ))
                    })?;
                    project.status = status;
                    project.updated_at = stamp;
                }
                Kind::Countdown => return Err(bad()),
            }
            result.id = Some(id.to_owned());
        }
        "schedule" => {
            let task = str_field(op, "task_id").or_else(|_| str_field(op, "id"))?;
            let start = str_field(op, "start")?;
            let end = opt_str(op, "end").unwrap_or_default();
            result.id = Some(ed.schedule_task(task, start, end)?);
        }
        "move" => {
            let key = str_field(op, "id").or_else(|_| str_field(op, "key"))?;
            let id = ed.resolve_entry(key)?;
            let start = time::parse_stamp(str_field(op, "start")?)
                .ok_or_else(|| anyhow!(tr("core.agenda.batch.error.invalid_start_time")))?;
            let end = match opt_str(op, "end") {
                Some(end) => time::parse_stamp(end)
                    .ok_or_else(|| anyhow!(tr("core.agenda.batch.error.invalid_end_time")))?,
                None => {
                    let entry = ed.data.entry(&id).ok_or_else(|| {
                        anyhow!(msg(
                            "core.agenda.error.entity_not_found_id",
                            &[("kind", Kind::Entry.label().to_owned()), ("id", id.clone())],
                        ))
                    })?;
                    let minutes = super::query::entry_minutes(entry).max(15);
                    start + chrono::Duration::minutes(minutes)
                }
            };
            ed.move_entry(&id, start, end)?;
            result.id = Some(id);
        }
        "confirm" => {
            let key = str_field(op, "key").or_else(|_| str_field(op, "id"))?;
            let status = EntryStatus::from_wire(opt_str(op, "status").unwrap_or("done"))
                .ok_or_else(|| anyhow!(tr("core.agenda.batch.error.invalid_entry_status")))?;
            let id = ed.confirm(key, status)?;
            if let Some(minutes) = op.get("actual_minutes").and_then(Value::as_u64) {
                ed.set_entry_status(&id, status, Some(minutes as u32))?;
            }
            result.id = Some(id);
        }
        "complete_block" => {
            let key = str_field(op, "id").or_else(|_| str_field(op, "key"))?;
            ed.ensure_entry_status_allowed(key, EntryStatus::Done)?;
            let id = ed.resolve_entry(key)?;
            let blocks = ed.complete_entry_and_task(&id)?;
            if op.get("cancel_future_blocks").and_then(Value::as_bool) == Some(true) {
                ed.cancel_future_entries(&blocks.entry_ids);
            } else {
                result.future_blocks = blocks.entry_ids;
            }
            result.id = Some(id);
        }
        "cancel_blocks" => {
            let ids: Vec<String> =
                serde_json::from_value(op.get("ids").cloned().unwrap_or_default())
                    .context(tr("core.agenda.batch.error.ids_array_required"))?;
            ed.cancel_future_entries(&ids);
        }
        "archive" => {
            let id = str_field(op, "id")?;
            ed.set_archived(
                id,
                op.get("archived").and_then(Value::as_bool).unwrap_or(true),
            )?;
            result.id = Some(id.to_owned());
        }
        "delete" => {
            let id = str_field(op, "id")?;
            let cancel = op
                .get("cancel_future_blocks")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let future_blocks = ed.future_blocks(id).entry_ids;
            ed.delete(id, cancel)?;
            if !cancel {
                result.future_blocks = future_blocks;
            }
            result.id = Some(id.to_owned());
        }
        "delete_open_tasks" => {
            let routine_ids = match (op.get("scope"), op.get("routine_ids")) {
                (Some(Value::String(scope)), None) if scope == "all" => None,
                (None, Some(value)) => {
                    let values: Vec<String> = serde_json::from_value(value.clone())
                        .context(tr("core.agenda.batch.error.invalid_fields"))?;
                    if values.is_empty() {
                        bail!("{}", tr("core.agenda.batch.error.invalid_fields"));
                    }
                    let mut ids = HashSet::with_capacity(values.len());
                    for value in values {
                        let id = value.trim();
                        if id.is_empty()
                            || Kind::of_id(id) != Some(Kind::Routine)
                            || !ed.data.routines.iter().any(|routine| routine.id == id)
                        {
                            bail!("{}", tr("core.agenda.batch.error.invalid_fields"));
                        }
                        ids.insert(id.to_owned());
                    }
                    Some(ids)
                }
                _ => bail!("{}", tr("core.agenda.batch.error.invalid_fields")),
            };
            let ids: Vec<String> = ed
                .data
                .tasks
                .iter()
                .filter(|task| {
                    super::query::is_visible_task(task)
                        && task.status.is_open()
                        && routine_ids.as_ref().is_none_or(|routines| {
                            task.routine_id
                                .as_ref()
                                .is_some_and(|routine_id| routines.contains(routine_id))
                        })
                })
                .map(|task| task.id.clone())
                .collect();
            result.future_blocks = ids
                .iter()
                .flat_map(|id| ed.future_blocks(id).entry_ids)
                .collect();
            for id in &ids {
                ed.delete(id, false)?;
            }
            result.deleted_count = Some(ids.len());
        }
        "restore" => {
            let id = str_field(op, "id")?;
            ed.restore(id)?;
            result.id = Some(id.to_owned());
        }
        "step" => {
            let id = str_field(op, "id")?;
            match opt_str(op, "action").unwrap_or("add") {
                "add" => ed.add_step(id, str_field(op, "title")?)?,
                "toggle" => ed.toggle_step(id, str_field(op, "step_id")?)?,
                "remove" => ed.remove_step(id, str_field(op, "step_id")?)?,
                other => bail!(
                    "{}",
                    msg(
                        "core.agenda.batch.error.invalid_step_action",
                        &[("action", other.to_owned())],
                    )
                ),
            }
            result.id = Some(id.to_owned());
        }
        "settings" => {
            let fields = op
                .get("fields")
                .ok_or_else(|| anyhow!(tr("core.agenda.batch.error.settings_fields_required")))?;
            ed.update_settings(&normalize_object(fields, &HashMap::new())?)?;
        }
        other => {
            let names: Vec<&str> = OPS.iter().map(|(n, _)| *n).collect();
            bail!(
                "{}",
                msg(
                    "core.agenda.batch.error.unknown_operation",
                    &[
                        ("operation", other.to_owned()),
                        ("operations", names.join("/")),
                    ],
                )
            );
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_task(ed: &mut Editor<'_>, title: &str, status: TaskStatus) -> String {
        let id = ed
            .create_task(TaskDraft {
                title: title.to_owned(),
                ..Default::default()
            })
            .unwrap();
        if status != TaskStatus::Todo {
            ed.set_task_status(&id, status).unwrap();
        }
        id
    }

    fn add_routine(ed: &mut Editor<'_>, id: &str, deleted: bool) {
        let deleted_at = deleted.then(|| ed.clock.utc.clone());
        ed.data.routines.push(Routine {
            id: id.to_owned(),
            deleted_at,
            ..Default::default()
        });
    }

    #[test]
    fn refs_chain_create_link_and_schedule() {
        let mut data = AgendaData::default();
        let now = time::parse_stamp("2026-09-25T08:00").unwrap();
        let mut ed = Editor::new(&mut data, Clock::fixed(now));
        let ops: Vec<Value> = serde_json::from_value(json!([
            {"op": "create", "kind": "wish", "ref": "w", "title": "身体更好"},
            {"op": "create", "kind": "goal", "ref": "g", "title": "跑完半马", "wishId": "$w", "criteria": ["21km 不停"]},
            {"op": "create", "kind": "task", "ref": "t", "title": "周末长距离", "goalId": "$g", "priority": "高", "estimateMinutes": 90},
            {"op": "schedule", "taskId": "$t", "start": "2026-09-27T07:00", "end": "2026-09-27T08:30"},
            {"op": "status", "id": "$t", "status": "done"},
        ]))
        .unwrap();
        let results = run(&mut ed, &ops).unwrap();
        assert_eq!(results.len(), 5);
        let task = data.tasks[0].clone();
        assert_eq!(task.priority, Priority::High);
        assert_eq!(task.goal_id.as_deref(), Some(data.goals[0].id.as_str()));
        assert_eq!(results[4].future_blocks, vec![data.entries[0].id.clone()]);
        assert_eq!(data.entries[0].status, EntryStatus::Planned);
    }

    #[test]
    fn a_failing_step_names_itself() {
        let mut data = AgendaData::default();
        let mut ed = Editor::new(&mut data, Clock::system());
        let ops = vec![json!({"op": "link", "id": "$nope", "parent": null})];
        let error = format!("{:#}", run(&mut ed, &ops).unwrap_err());
        assert!(error.contains("第 1 步"), "{error}");
    }

    #[test]
    fn goal_and_countdown_accept_unambiguous_legacy_fields() {
        let mut data = AgendaData::default();
        let mut ed = Editor::new(&mut data, Clock::system());
        run(
            &mut ed,
            &[
                json!({"op":"create", "kind":"wish", "ref":"wish", "title":"考研"}),
                json!({"op":"create", "kind":"goal", "ref":"goal", "title":"备考",
                "parent":"$wish", "start":"2026-11-25", "due":"2027-12-25"}),
                json!({"op":"create", "kind":"countdown", "title":"初试", "date":"2027-12-25"}),
            ],
        )
        .unwrap();
        assert_eq!(
            data.goals[0].wish_id.as_deref(),
            Some(data.wishes[0].id.as_str())
        );
        assert_eq!(data.goals[0].start_date.as_deref(), Some("2026-11-25"));
        assert_eq!(data.goals[0].target_date.as_deref(), Some("2027-12-25"));
        assert_eq!(data.countdowns[0].target_date, "2027-12-25");

        let id = data.goals[0].id.clone();
        let mut ed = Editor::new(&mut data, Clock::system());
        let error = run(
            &mut ed,
            &[json!({"op":"update", "id":id, "fields":{
                "due":"2027-12-26", "targetDate":"2027-12-27"
            }})],
        )
        .unwrap_err();
        let error = format!("{error:#}");
        assert!(
            error.contains("`due`") && error.contains("`target_date`"),
            "{error}"
        );
        assert_eq!(ed.data.goals[0].target_date.as_deref(), Some("2027-12-25"));
        run(
            &mut ed,
            &[json!({"op":"update", "id":id, "fields":{
                "due":"2027-12-26", "targetDate":"2027-12-26"
            }})],
        )
        .unwrap();
        assert_eq!(ed.data.goals[0].target_date.as_deref(), Some("2027-12-26"));
    }

    #[test]
    fn delete_open_tasks_all_only_soft_deletes_visible_open_tasks() {
        let mut data = AgendaData::default();
        let now = time::parse_stamp("2026-09-25T08:00").unwrap();
        let mut ed = Editor::new(&mut data, Clock::fixed(now));
        let todo = add_task(&mut ed, "普通待办", TaskStatus::Todo);
        let doing = add_task(&mut ed, "进行中的待办", TaskStatus::Doing);
        let done = add_task(&mut ed, "已完成", TaskStatus::Done);
        let failed = add_task(&mut ed, "未能完成", TaskStatus::Failed);
        let archived = add_task(&mut ed, "已归档", TaskStatus::Todo);
        ed.set_archived(&archived, true).unwrap();
        let already_deleted = add_task(&mut ed, "已删除", TaskStatus::Todo);
        ed.delete(&already_deleted, false).unwrap();
        let template = add_task(&mut ed, "旧共享模板", TaskStatus::Todo);
        ed.data
            .tasks
            .iter_mut()
            .find(|task| task.id == template)
            .unwrap()
            .recurrence_template = true;

        let past_block = ed
            .schedule_task(&todo, "2026-09-24T09:00", "2026-09-24T10:00")
            .unwrap();
        let future_block = ed
            .schedule_task(&todo, "2026-09-26T09:00", "2026-09-26T10:00")
            .unwrap();
        let routine_id = "rtn-trashed";
        add_routine(&mut ed, routine_id, true);
        let generated = add_task(&mut ed, "重复事项发生", TaskStatus::Todo);
        ed.data
            .tasks
            .iter_mut()
            .find(|task| task.id == generated)
            .unwrap()
            .routine_id = Some(routine_id.to_owned());

        let results = run(
            &mut ed,
            &[json!({"op": "delete_open_tasks", "scope": "all"})],
        )
        .unwrap();

        assert_eq!(results[0].deleted_count, Some(3));
        assert_eq!(results[0].future_blocks, vec![future_block.clone()]);
        assert_eq!(results[0].to_json()["deletedCount"], 3);
        for id in [&todo, &doing, &generated] {
            assert!(ed.data.task(id).unwrap().deleted_at.is_some());
        }
        for id in [&done, &failed, &archived, &template] {
            assert!(ed.data.task(id).unwrap().deleted_at.is_none());
        }
        assert!(ed.data.task(&already_deleted).unwrap().deleted_at.is_some());
        assert_eq!(
            ed.data.entry(&past_block).unwrap().status,
            EntryStatus::Planned
        );
        assert_eq!(
            ed.data.entry(&future_block).unwrap().status,
            EntryStatus::Planned
        );
    }

    #[test]
    fn delete_open_tasks_can_be_scoped_to_trashed_routines() {
        let mut data = AgendaData::default();
        let now = time::parse_stamp("2026-09-25T08:00").unwrap();
        let mut ed = Editor::new(&mut data, Clock::fixed(now));
        let selected_routine = "rtn-selected";
        let other_routine = "rtn-other";
        add_routine(&mut ed, selected_routine, true);
        add_routine(&mut ed, other_routine, false);
        let selected_task = add_task(&mut ed, "选中的发生", TaskStatus::Todo);
        let other_task = add_task(&mut ed, "其他发生", TaskStatus::Doing);
        let standalone = add_task(&mut ed, "独立任务", TaskStatus::Todo);
        for (task_id, routine_id) in [
            (&selected_task, selected_routine),
            (&other_task, other_routine),
        ] {
            ed.data
                .tasks
                .iter_mut()
                .find(|task| task.id == *task_id)
                .unwrap()
                .routine_id = Some(routine_id.to_owned());
        }

        let results = run(
            &mut ed,
            &[json!({"op": "delete_open_tasks", "routineIds": [selected_routine]})],
        )
        .unwrap();

        assert_eq!(results[0].deleted_count, Some(1));
        assert!(ed.data.task(&selected_task).unwrap().deleted_at.is_some());
        assert!(ed.data.task(&other_task).unwrap().deleted_at.is_none());
        assert!(ed.data.task(&standalone).unwrap().deleted_at.is_none());
    }

    #[test]
    fn delete_open_tasks_rejects_ambiguous_and_unknown_scopes() {
        let mut data = AgendaData::default();
        let now = time::parse_stamp("2026-09-25T08:00").unwrap();
        let mut ed = Editor::new(&mut data, Clock::fixed(now));
        let task = add_task(&mut ed, "保持不变", TaskStatus::Todo);
        add_routine(&mut ed, "rtn-known", true);
        for operation in [
            json!({"op": "delete_open_tasks"}),
            json!({"op": "delete_open_tasks", "scope": "all", "routineIds": ["rtn-known"]}),
            json!({"op": "delete_open_tasks", "routineIds": []}),
            json!({"op": "delete_open_tasks", "routineIds": ["rtn-unknown"]}),
        ] {
            assert!(run(&mut ed, &[operation]).is_err());
            assert!(ed.data.task(&task).unwrap().deleted_at.is_none());
        }
    }

    #[test]
    fn delete_keeps_future_blocks_and_reports_them_by_default() {
        let mut data = AgendaData::default();
        let now = time::parse_stamp("2026-09-25T08:00").unwrap();
        let mut ed = Editor::new(&mut data, Clock::fixed(now));
        let task = add_task(&mut ed, "待删除", TaskStatus::Todo);
        let future = ed
            .schedule_task(&task, "2026-09-26T09:00", "2026-09-26T10:00")
            .unwrap();

        let results = run(&mut ed, &[json!({"op": "delete", "id": task})]).unwrap();

        assert_eq!(results[0].future_blocks, vec![future.clone()]);
        assert_eq!(ed.data.entry(&future).unwrap().status, EntryStatus::Planned);
    }
}
