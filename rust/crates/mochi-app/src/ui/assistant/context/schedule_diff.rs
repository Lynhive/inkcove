//! 日程提案的可定位行。保持操作身份与快照，展示不改动原提案。
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleChange {
    pub operation_index: usize,
    pub collection: String,
    pub id: String,
    pub operation: String,
    pub summary: String,
}

impl ScheduleChange {
    pub fn location_label(&self, status: &str) -> &'static str {
        if self.id.is_empty() || self.collection.is_empty() {
            return super::super::tr("ui.assistant.schedule_change.missing_record");
        }
        match (status, self.operation.as_str()) {
            ("applied", "delete") => super::super::tr("ui.assistant.schedule_change.deleted"),
            ("applied", _) => super::super::tr("ui.assistant.schedule_change.locate"),
            (_, "create") => super::super::tr("ui.assistant.schedule_change.pending_create"),
            _ => super::super::tr("ui.assistant.schedule_change.locate"),
        }
    }

    pub fn is_locatable(&self, status: &str) -> bool {
        !self.id.is_empty()
            && !self.collection.is_empty()
            && !matches!(
                (status, self.operation.as_str()),
                ("applied", "delete") | (_, "create")
            )
    }
}

pub(super) fn changes(raw: &Value) -> Vec<ScheduleChange> {
    raw["operations"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(operation_index, operation)| {
            operation.as_object()?;
            let collection = value_string(operation, "collection").unwrap_or_default();
            let id = value_string(operation, "id").unwrap_or_default();
            let action = value_string(operation, "type").unwrap_or_default();
            let summary = value_string(operation, "summary")
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| {
                    let noun = tr(match collection.as_str() {
                        "entry" => "ui.agenda.kind.entry",
                        "task" => "ui.agenda.kind.task",
                        "goal" => "ui.agenda.kind.goal",
                        "wish" => "ui.agenda.kind.wish",
                        "project" => "ui.agenda.kind.project",
                        "routine" => "ui.agenda.kind.routine",
                        _ => "ui.agenda.kind.record",
                    });
                    let verb = tr(match action.as_str() {
                        "create" => "ui.assistant.schedule_change.verb.create",
                        "delete" => "ui.assistant.schedule_change.verb.delete",
                        _ => "ui.assistant.schedule_change.verb.update",
                    });
                    let title = value_string(&operation["after"], "title")
                        .or_else(|| value_string(&operation["after"], "name"))
                        .or_else(|| value_string(&operation["before"], "title"))
                        .or_else(|| value_string(&operation["before"], "name"))
                        .unwrap_or_else(|| id.clone());
                    msg(
                        "ui.assistant.schedule_change.summary",
                        &[
                            ("action", verb.to_owned()),
                            ("kind", noun.to_owned()),
                            ("title", title),
                        ],
                    )
                });
            Some(ScheduleChange {
                operation_index,
                collection,
                id,
                operation: action,
                summary,
            })
        })
        .collect()
}

/// 自动生成的 Markdown 列表由结构化卡片呈现，否则折叠后正文仍会
/// 展示完整清单。只识别精确的历史生成格式，保留用户写入的说明文字。
pub fn schedule_card_replaces_body(card: &PendingCard, content: &str) -> bool {
    if card.kind != PendingCardKind::ScheduleDiff {
        return false;
    }
    let Ok(proposal) = mochi_core::agenda::Proposal::from_value(&card.raw) else {
        return false;
    };
    let preview = proposal.preview_markdown();
    content == preview || content == format!("{}\n\n{preview}", proposal.summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn schedule_change_rows_preserve_all_record_kinds_ids_and_original_indices() {
        let mut operations = vec![Value::Null];
        for kind in ["entry", "task", "goal", "wish", "project", "routine"] {
            operations.push(json!({
                "type":"update", "collection":kind, "id":format!("{kind}-id"),
                "before":{"title":"旧标题"}, "after":{"title":"新标题"},
            }));
        }
        let raw = json!({"operations":operations});
        let rows = changes(&raw);
        assert_eq!(rows.len(), 6);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(row.operation_index, index + 1);
            assert_eq!(row.id, format!("{}-id", row.collection));
            assert!(row.summary.contains("新标题"));
        }
        assert_eq!(raw["operations"][1]["id"], "entry-id");
    }

    #[test]
    fn schedule_change_hints_distinguish_uncreated_and_deleted_records() {
        let raw = json!({"operations":[
            {"type":"create","collection":"task","id":"new-task","summary":"新建任务"},
            {"type":"delete","collection":"goal","id":"gone-goal","summary":"删除目标"},
        ]});
        let rows = changes(&raw);
        assert_eq!(rows[0].location_label("pending"), "待创建");
        assert_eq!(rows[0].location_label("applied"), "定位");
        assert_eq!(rows[1].location_label("pending"), "定位");
        assert_eq!(rows[1].location_label("applied"), "已删除");
    }

    #[test]
    fn schedule_card_replaces_only_generated_legacy_preview_body() {
        let raw = json!({"id":"proposal", "summary":"调整一条任务", "status":"applied", "operations":[
            {"type":"update","collection":"task","id":"task-1","summary":"修改任务「学习」"},
        ]});
        let card = pending_card_from_value(
            "pendingScheduleDiff",
            PendingCardKind::ScheduleDiff,
            raw.clone(),
            None,
        )
        .unwrap();
        let preview = mochi_core::agenda::Proposal::from_value(&raw)
            .unwrap()
            .preview_markdown();
        assert!(schedule_card_replaces_body(
            &card,
            &format!("调整一条任务\n\n{preview}")
        ));
        assert!(schedule_card_replaces_body(&card, &preview));
        assert!(!schedule_card_replaces_body(
            &card,
            "已调整任务，接下来建议先完成学习。"
        ));
    }
}
