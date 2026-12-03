use super::*;

pub(super) fn quick_nav_row(item: crate::quick_navigation::Item, action: Option<Action>) -> Row {
    let title = if item.name.trim().is_empty() {
        item.target.clone()
    } else {
        item.name
    };
    let detail = if item.note.trim().is_empty() {
        item.target
    } else {
        format!("{} · {}", item.target, item.note)
    };
    Row {
        id: format!("quick-nav:{}", item.id),
        title: clip_provider_text(&title, 96),
        detail: clip_provider_text(&detail, 220),
        action,
        checked: None,
        meta: Default::default(),
    }
}

pub(super) fn clip_provider_text(value: &str, limit: usize) -> String {
    crate::text_util::truncate_with_ellipsis(value, limit, "…")
}

pub(super) fn module_entry(module: Module, title: &str, detail: &str) -> Row {
    Row {
        id: format!("module:{}:{}", module.wire_name(), title),
        title: title.into(),
        detail: detail.into(),
        action: Some(Action::OpenModule(module.wire_name().into())),
        checked: None,
        meta: Default::default(),
    }
}

pub(super) fn capture_row(item: CaptureItem) -> Row {
    let detail = item
        .content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Row {
        id: item.id,
        title: crate::text_util::truncate_chars(&detail, 64).to_owned(),
        detail,
        action: Some(Action::OpenModule(Module::Inbox.wire_name().into())),
        checked: None,
        meta: Default::default(),
    }
}

pub(super) fn value_rows_from_value(value: Value) -> Vec<Row> {
    let values = match value {
        Value::Array(values) => values,
        Value::Object(mut object) => {
            for key in ["items", "entries", "files", "sessions", "data"] {
                if let Some(Value::Array(values)) = object.remove(key) {
                    return values.into_iter().filter_map(value_to_row).collect();
                }
            }
            return Vec::new();
        }
        _ => return Vec::new(),
    };
    values.into_iter().filter_map(value_to_row).collect()
}

pub(super) fn value_to_row(value: Value) -> Option<Row> {
    let value = if let Value::String(path) = value {
        serde_json::json!({"path":path})
    } else {
        value
    };
    let object = value.as_object()?;
    let raw_path = ["path", "filePath", "relativePath"]
        .iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str))?;
    let title = ["title", "name", "label", "path", "id"]
        .iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str))
        .filter(|text| !text.trim().is_empty())?
        .to_owned();
    let detail = ["detail", "description", "note", "target", "updatedAt"]
        .iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str))
        .unwrap_or("")
        .to_owned();
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or(&title)
        .to_owned();
    Some(Row {
        id,
        title,
        detail,
        action: Some(Action::OpenFile(raw_path.into())),
        checked: object.get("checked").and_then(Value::as_bool),
        meta: Default::default(),
    })
}
