//! `.mcb` 多维表格按表、字段、视图与记录行（`record_id` / 单元格 `field_id`）的三路合并。
//!
//! 两台设备离线编辑同一张 `.mcb` 表的不同记录行、甚至同一记录行的不同列时，
//! 自动合并为单一合法 `.mcb` 文档，避免整表退化为两份冲突副本。
use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value};

use crate::base::{
    parse_base_document, serialize_base_document, BaseDocument, BaseField, BaseOption, BaseRecord,
    BaseTable, BaseView, FieldType,
};

pub(super) fn is_mcb_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".mcb")
}

pub(super) fn merge_mcb_bytes(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Option<Vec<u8>> {
    let local_doc = parse_base_document(std::str::from_utf8(local).ok()?).ok()?;
    let remote_doc = parse_base_document(std::str::from_utf8(remote).ok()?).ok()?;
    let base_doc = base
        .and_then(|raw| std::str::from_utf8(raw).ok())
        .and_then(|text| parse_base_document(text).ok());
    let merged = merge_base_document(base_doc.as_ref(), &local_doc, &remote_doc);
    serialize_base_document(&merged)
        .ok()
        .map(String::into_bytes)
}

fn merge_base_document(
    base: Option<&BaseDocument>,
    local: &BaseDocument,
    remote: &BaseDocument,
) -> BaseDocument {
    let base_tables = index_by(base.map(|b| &b.tables[..]).unwrap_or(&[]), |t| &t.id);
    let (local_order, local_tables) = index_ordered(&local.tables, |t| &t.id);
    let (remote_order, remote_tables) = index_ordered(&remote.tables, |t| &t.id);
    let order = combine_order(remote_order, local_order, &remote_tables);
    let has_base = base.is_some();

    let mut tables = Vec::new();
    for id in order {
        let (b, l, r) = (
            base_tables.get(id.as_str()).copied(),
            local_tables.get(id.as_str()).copied(),
            remote_tables.get(id.as_str()).copied(),
        );
        match (l, r) {
            (Some(l), Some(r)) => tables.push(merge_table(b, l, r)),
            (Some(only), None) | (None, Some(only)) => {
                if has_base && b.is_some_and(|base_t| same_table_content(base_t, only)) {
                    continue;
                }
                tables.push(only.clone());
            }
            (None, None) => {}
        }
    }
    if tables.is_empty() {
        tables = remote.tables.clone();
    }

    let table_ids: HashSet<&str> = tables.iter().map(|t| t.id.as_str()).collect();
    let preferred_active = pick_three_way(
        base.map(|b| &b.active_table_id),
        &local.active_table_id,
        &remote.active_table_id,
    )
    .clone();
    let active_table_id = match preferred_active {
        Some(id) if table_ids.contains(id.as_str()) => Some(id),
        Some(_) => tables.first().map(|t| t.id.clone()),
        None => None,
    };

    BaseDocument {
        format: remote.format.clone(),
        version: remote.version.max(local.version),
        tables,
        active_table_id,
        extra: merge_map(base.map(|b| &b.extra), &local.extra, &remote.extra, &[]),
    }
}

fn same_table_content(a: &BaseTable, b: &BaseTable) -> bool {
    a.id == b.id
        && a.name == b.name
        && a.fields == b.fields
        && a.records == b.records
        && a.views == b.views
        && a.extra == b.extra
}

fn merge_table(base: Option<&BaseTable>, local: &BaseTable, remote: &BaseTable) -> BaseTable {
    let name = pick_three_way(base.map(|b| &b.name), &local.name, &remote.name).clone();
    let mut fields = merge_fields(base.map(|b| &b.fields[..]), &local.fields, &remote.fields);
    if fields.is_empty() {
        fields = remote.fields.clone();
    }
    let valid_field_ids: HashSet<String> = fields.iter().map(|f| f.id.clone()).collect();
    let field_types: HashMap<String, FieldType> = fields
        .iter()
        .map(|f| (f.id.clone(), f.field_type))
        .collect();

    let records = merge_table_records(
        base.map(|b| &b.records[..]),
        &local.records,
        &remote.records,
        &valid_field_ids,
    );

    let mut views = merge_views(
        base.map(|b| &b.views[..]),
        &local.views,
        &remote.views,
        &valid_field_ids,
        &field_types,
    );
    if views.is_empty() {
        views = remote
            .views
            .iter()
            .cloned()
            .map(|v| sanitize_view(v, &valid_field_ids, &field_types))
            .collect();
    }
    let view_ids: HashSet<&str> = views.iter().map(|v| v.id.as_str()).collect();
    let preferred_view = pick_three_way(
        base.map(|b| &b.active_view_id),
        &local.active_view_id,
        &remote.active_view_id,
    )
    .clone();
    let active_view_id = match preferred_view {
        Some(id) if view_ids.contains(id.as_str()) => Some(id),
        Some(_) => views.first().map(|v| v.id.clone()),
        None => None,
    };

    BaseTable {
        id: remote.id.clone(),
        name,
        fields,
        records,
        views,
        active_view_id,
        extra: merge_map(base.map(|b| &b.extra), &local.extra, &remote.extra, &[]),
    }
}

fn merge_fields(
    base: Option<&[BaseField]>,
    local: &[BaseField],
    remote: &[BaseField],
) -> Vec<BaseField> {
    let base_map = index_by(base.unwrap_or(&[]), |f| &f.id);
    let (local_order, local_map) = index_ordered(local, |f| &f.id);
    let (remote_order, remote_map) = index_ordered(remote, |f| &f.id);
    let order = combine_order(remote_order, local_order, &remote_map);
    let has_base = base.is_some();

    let mut out = Vec::new();
    for id in order {
        let (b, l, r) = (
            base_map.get(id.as_str()).copied(),
            local_map.get(id.as_str()).copied(),
            remote_map.get(id.as_str()).copied(),
        );
        match (l, r) {
            (Some(l), Some(r)) => out.push(merge_field(b, l, r)),
            (Some(only), None) | (None, Some(only)) => {
                if has_base && b.is_some_and(|bf| bf == only) {
                    continue;
                }
                out.push(only.clone());
            }
            (None, None) => {}
        }
    }
    out
}

fn merge_field(base: Option<&BaseField>, local: &BaseField, remote: &BaseField) -> BaseField {
    if local == remote {
        return remote.clone();
    }
    if base.is_some_and(|b| b == local) {
        return remote.clone();
    }
    if base.is_some_and(|b| b == remote) {
        return local.clone();
    }
    let options = merge_options(
        base.map(|b| &b.options[..]),
        &local.options,
        &remote.options,
    );
    BaseField {
        id: remote.id.clone(),
        name: pick_three_way(base.map(|b| &b.name), &local.name, &remote.name).clone(),
        field_type: *pick_three_way(
            base.map(|b| &b.field_type),
            &local.field_type,
            &remote.field_type,
        ),
        options,
        width: *pick_three_way(base.map(|b| &b.width), &local.width, &remote.width),
        formula: pick_three_way(base.map(|b| &b.formula), &local.formula, &remote.formula).clone(),
        extra: merge_map(base.map(|b| &b.extra), &local.extra, &remote.extra, &[]),
    }
}

fn merge_options(
    base: Option<&[BaseOption]>,
    local: &[BaseOption],
    remote: &[BaseOption],
) -> Vec<BaseOption> {
    let base_map = index_by(base.unwrap_or(&[]), |o| &o.id);
    let (local_order, local_map) = index_ordered(local, |o| &o.id);
    let (remote_order, remote_map) = index_ordered(remote, |o| &o.id);
    let order = combine_order(remote_order, local_order, &remote_map);
    let has_base = base.is_some();

    let mut out = Vec::new();
    for id in order {
        let (b, l, r) = (
            base_map.get(id.as_str()).copied(),
            local_map.get(id.as_str()).copied(),
            remote_map.get(id.as_str()).copied(),
        );
        match (l, r) {
            (Some(l), Some(r)) => {
                if base.is_some() && b == Some(r) && b != Some(l) {
                    out.push(l.clone());
                } else {
                    out.push(r.clone());
                }
            }
            (Some(only), None) | (None, Some(only)) => {
                if has_base && b == Some(only) {
                    continue;
                }
                out.push(only.clone());
            }
            (None, None) => {}
        }
    }
    out
}

fn merge_table_records(
    base: Option<&[BaseRecord]>,
    local: &[BaseRecord],
    remote: &[BaseRecord],
    valid_field_ids: &HashSet<String>,
) -> Vec<BaseRecord> {
    let base_map = index_by(base.unwrap_or(&[]), |r| &r.id);
    let (local_order, local_map) = index_ordered(local, |r| &r.id);
    let (remote_order, remote_map) = index_ordered(remote, |r| &r.id);
    let order = combine_order(remote_order, local_order, &remote_map);
    let has_base = base.is_some();

    let mut out = Vec::new();
    for id in order {
        let (b, l, r) = (
            base_map.get(id.as_str()).copied(),
            local_map.get(id.as_str()).copied(),
            remote_map.get(id.as_str()).copied(),
        );
        match (l, r) {
            (Some(l), Some(r)) => out.push(merge_record(b, l, r, valid_field_ids)),
            (Some(only), None) | (None, Some(only)) => {
                if has_base && b.is_some_and(|br| br == only) {
                    continue;
                }
                out.push(sanitize_record(only.clone(), valid_field_ids));
            }
            (None, None) => {}
        }
    }
    out
}

fn record_updated_stamp(record: &BaseRecord) -> &str {
    record
        .extra
        .get("updatedAt")
        .or_else(|| record.extra.get("updated_at"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn merge_record(
    base: Option<&BaseRecord>,
    local: &BaseRecord,
    remote: &BaseRecord,
    valid_field_ids: &HashSet<String>,
) -> BaseRecord {
    if local == remote {
        return sanitize_record(remote.clone(), valid_field_ids);
    }
    if base.is_some_and(|b| b == local) {
        return sanitize_record(remote.clone(), valid_field_ids);
    }
    if base.is_some_and(|b| b == remote) {
        return sanitize_record(local.clone(), valid_field_ids);
    }

    let l_stamp = record_updated_stamp(local);
    let r_stamp = record_updated_stamp(remote);
    let l_future = super::is_implausibly_future_iso(l_stamp);
    let r_future = super::is_implausibly_future_iso(r_stamp);
    let local_newer = if l_future && !r_future && !r_stamp.is_empty() {
        false
    } else if r_future && !l_future && !l_stamp.is_empty() {
        true
    } else {
        l_stamp > r_stamp
    };
    let mut field_keys = BTreeSet::new();
    field_keys.extend(remote.values.keys().cloned());
    field_keys.extend(local.values.keys().cloned());

    let mut values = Map::new();
    for fid in field_keys {
        if !valid_field_ids.contains(&fid) {
            continue;
        }
        let bv = base.and_then(|b| b.values.get(&fid));
        let lv = local.values.get(&fid);
        let rv = remote.values.get(&fid);
        let chosen = if lv == rv || (base.is_some() && lv == bv) {
            rv
        } else if base.is_some() && rv == bv {
            lv
        } else if base.is_none() {
            match (lv, rv) {
                (Some(l), Some(r)) => Some(if local_newer { l } else { r }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            }
        } else if local_newer {
            lv
        } else {
            rv
        };
        if let Some(val) = chosen {
            values.insert(fid, val.clone());
        }
    }

    let mut extra = merge_map(
        base.map(|b| &b.extra),
        &local.extra,
        &remote.extra,
        &["createdAt", "updatedAt"],
    );
    let created = [
        local.extra.get("createdAt").and_then(Value::as_str),
        remote.extra.get("createdAt").and_then(Value::as_str),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .min();
    if let Some(created) = created {
        extra.insert("createdAt".into(), Value::String(created.to_owned()));
    }
    let updated = [
        local.extra.get("updatedAt").and_then(Value::as_str),
        remote.extra.get("updatedAt").and_then(Value::as_str),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .map(super::clamp_iso_now)
    .max();
    if let Some(updated) = updated {
        extra.insert("updatedAt".into(), Value::String(updated));
    }

    BaseRecord {
        id: remote.id.clone(),
        values,
        extra,
    }
}

fn sanitize_record(mut record: BaseRecord, valid_field_ids: &HashSet<String>) -> BaseRecord {
    record.values.retain(|fid, _| valid_field_ids.contains(fid));
    record
}

fn merge_views(
    base: Option<&[BaseView]>,
    local: &[BaseView],
    remote: &[BaseView],
    valid_field_ids: &HashSet<String>,
    field_types: &HashMap<String, FieldType>,
) -> Vec<BaseView> {
    let base_map = index_by(base.unwrap_or(&[]), |v| &v.id);
    let (local_order, local_map) = index_ordered(local, |v| &v.id);
    let (remote_order, remote_map) = index_ordered(remote, |v| &v.id);
    let order = combine_order(remote_order, local_order, &remote_map);
    let has_base = base.is_some();

    let mut out = Vec::new();
    for id in order {
        let (b, l, r) = (
            base_map.get(id.as_str()).copied(),
            local_map.get(id.as_str()).copied(),
            remote_map.get(id.as_str()).copied(),
        );
        match (l, r) {
            (Some(l), Some(r)) => {
                let chosen = if base.is_some() && b == Some(r) && b != Some(l) {
                    l.clone()
                } else {
                    r.clone()
                };
                out.push(sanitize_view(chosen, valid_field_ids, field_types));
            }
            (Some(only), None) | (None, Some(only)) => {
                if has_base && b == Some(only) {
                    continue;
                }
                out.push(sanitize_view(only.clone(), valid_field_ids, field_types));
            }
            (None, None) => {}
        }
    }
    out
}

fn sanitize_view(
    mut view: BaseView,
    valid_field_ids: &HashSet<String>,
    field_types: &HashMap<String, FieldType>,
) -> BaseView {
    if view
        .group_by
        .as_ref()
        .is_some_and(|fid| field_types.get(fid) != Some(&FieldType::SingleSelect))
    {
        view.group_by = None;
    }
    view.sorts.retain(|s| valid_field_ids.contains(&s.field_id));
    view.filters
        .retain(|f| valid_field_ids.contains(&f.field_id));
    view.hidden_field_ids
        .retain(|fid| valid_field_ids.contains(fid));
    view.summaries
        .retain(|fid, _| valid_field_ids.contains(fid));
    view
}

fn pick_three_way<'a, T: PartialEq>(base: Option<&'a T>, local: &'a T, remote: &'a T) -> &'a T {
    if base.is_some_and(|b| b == remote && b != local) {
        local
    } else {
        remote
    }
}

fn merge_map(
    base: Option<&Map<String, Value>>,
    local: &Map<String, Value>,
    remote: &Map<String, Value>,
    skip: &[&str],
) -> Map<String, Value> {
    let mut out = remote.clone();
    for (k, v) in local {
        if skip.contains(&k.as_str()) {
            continue;
        }
        let bv = base.and_then(|b| b.get(k));
        let rv = remote.get(k);
        if rv.is_none() || (base.is_some() && bv == rv && Some(v) != bv) {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn index_by<'a, T>(items: &'a [T], id_of: impl Fn(&'a T) -> &'a str) -> HashMap<&'a str, &'a T> {
    let mut map = HashMap::new();
    for item in items {
        map.entry(id_of(item)).or_insert(item);
    }
    map
}

fn index_ordered<'a, T>(
    items: &'a [T],
    id_of: impl Fn(&'a T) -> &'a str,
) -> (Vec<String>, HashMap<&'a str, &'a T>) {
    let mut order = Vec::new();
    let mut map = HashMap::new();
    for item in items {
        let id = id_of(item);
        if map.insert(id, item).is_none() {
            order.push(id.to_owned());
        }
    }
    (order, map)
}

fn combine_order<T>(
    mut remote_order: Vec<String>,
    local_order: Vec<String>,
    remote_map: &HashMap<&str, T>,
) -> Vec<String> {
    remote_order.extend(
        local_order
            .into_iter()
            .filter(|id| !remote_map.contains_key(id.as_str())),
    );
    remote_order
}
