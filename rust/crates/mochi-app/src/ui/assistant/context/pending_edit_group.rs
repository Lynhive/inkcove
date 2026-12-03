use mochi_core::ai::session::AiStoredMessage;
use serde_json::Value;

/// One visible pendingEdit message in a contiguous approval group.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingEditGroupItem {
    pub message_index: usize,
    pub value: Value,
}

impl PendingEditGroupItem {
    pub fn status(&self) -> &str {
        self.value
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("pending")
    }

    pub fn inbox_id(&self) -> Option<&str> {
        self.value
            .get("inboxId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    }

    pub fn operation_id(&self) -> Option<&str> {
        self.value
            .get("operationId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    }

    pub fn path(&self) -> &str {
        self.value
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_else(|| mochi_i18n::text("ui.assistant.pending_edit.default_path"))
    }

    pub fn summary(&self) -> &str {
        self.value
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_else(|| mochi_i18n::text("ui.assistant.pending_edit.default_summary"))
    }

    pub fn start_line(&self) -> Option<u64> {
        self.value.get("startLine").and_then(Value::as_u64)
    }

    pub fn end_line(&self) -> Option<u64> {
        self.value.get("endLine").and_then(Value::as_u64)
    }

    pub fn error(&self) -> Option<&str> {
        self.value
            .get("error")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    }
}

/// All adjacent local-edit cards that belong to one visible assistant turn.
/// A normal message is a boundary. An absent approvalGroupId is kept as its
/// own legacy key so old runs with consecutive cards are merged as well.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingEditGroup {
    pub anchor_index: usize,
    pub message_indices: Vec<usize>,
    pub approval_group_id: Option<String>,
    pub items: Vec<PendingEditGroupItem>,
}

impl PendingEditGroup {
    pub fn pending_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.status() == "pending")
            .count()
    }

    pub fn applied_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.status() == "applied")
            .count()
    }

    pub fn rejected_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.status() == "rejected")
            .count()
    }

    pub fn failed_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.status(), "error" | "conflict"))
            .count()
    }

    pub fn first_error(&self) -> Option<&str> {
        self.items
            .iter()
            .filter(|item| matches!(item.status(), "error" | "conflict"))
            .find_map(PendingEditGroupItem::error)
    }

    pub fn is_merged(&self) -> bool {
        self.items.len() > 1
    }
}

/// Build groups from the current visible-message sequence. This deliberately
/// coalesces adjacent legacy cards without a group id, while a regular user
/// or assistant message, or a different explicit group id, starts a new group.
pub fn pending_edit_groups(records: &[&AiStoredMessage]) -> Vec<PendingEditGroup> {
    let mut groups: Vec<PendingEditGroup> = Vec::new();

    for (message_index, message) in records.iter().enumerate() {
        let Some(value) = message.get("pendingEdit").filter(|value| value.is_object()) else {
            continue;
        };
        let approval_group_id = value
            .get("approvalGroupId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let item = PendingEditGroupItem {
            message_index,
            value: value.clone(),
        };
        let adjacent = groups.last().is_some_and(|group| {
            group.message_indices.last().copied() == Some(message_index.saturating_sub(1))
                && group.approval_group_id == approval_group_id
        });
        if adjacent {
            let group = groups.last_mut().expect("checked above");
            group.message_indices.push(message_index);
            group.items.push(item);
        } else {
            groups.push(PendingEditGroup {
                anchor_index: message_index,
                message_indices: vec![message_index],
                approval_group_id,
                items: vec![item],
            });
        }
    }

    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(status: &str, group_id: Option<&str>, inbox_id: &str) -> AiStoredMessage {
        let mut message = AiStoredMessage::new("assistant", "建议修改");
        let mut value = serde_json::json!({
            "inboxId": inbox_id,
            "path": "note.md",
            "startLine": 8,
            "endLine": 9,
            "summary": "替换旧用词",
            "status": status,
        });
        if let Some(group_id) = group_id {
            value["approvalGroupId"] = serde_json::json!(group_id);
        }
        message.set("pendingEdit", value);
        message
    }

    #[test]
    fn adjacent_legacy_cards_merge_and_keep_each_real_status() {
        let messages = [edit("applied", None, "one"), edit("error", None, "two")];
        let records = messages.iter().collect::<Vec<_>>();
        let groups = pending_edit_groups(&records);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].message_indices, vec![0, 1]);
        assert_eq!(groups[0].applied_count(), 1);
        assert_eq!(groups[0].failed_count(), 1);
        assert_eq!(groups[0].pending_count(), 0);
    }

    #[test]
    fn regular_messages_and_explicit_group_ids_are_boundaries() {
        let mut boundary = AiStoredMessage::new("assistant", "正常回复");
        boundary.set("id", serde_json::json!("boundary"));
        let messages = [
            edit("pending", Some("run-a"), "one"),
            edit("pending", Some("run-a"), "two"),
            boundary,
            edit("pending", Some("run-b"), "three"),
        ];
        let records = messages.iter().collect::<Vec<_>>();
        let groups = pending_edit_groups(&records);

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].message_indices, vec![0, 1]);
        assert_eq!(groups[0].approval_group_id.as_deref(), Some("run-a"));
        assert_eq!(groups[1].message_indices, vec![3]);
        assert_eq!(groups[1].approval_group_id.as_deref(), Some("run-b"));
    }
}
