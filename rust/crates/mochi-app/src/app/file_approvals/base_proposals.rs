//! 基于共同磁盘基线合并相互独立的多维表格记录提案。
use super::{same_proposal_content, InboxEntry};

fn base_schema_without_records(
    mut document: mochi_core::base::BaseDocument,
) -> mochi_core::base::BaseDocument {
    document.active_table_id = None;
    for table in &mut document.tables {
        table.records.clear();
        table.active_view_id = None;
    }
    document
}

/// 合并同一份已保存基准生成的多个独立 `.mcb` 提案。基础工具目前提交的是
/// 整文件覆盖，按顺序逐个应用会让第一个之后的所有条目全部过期。合并基于
/// 稳定的表/记录/字段 id 进行，遇到改表结构、删除或值重叠冲突时直接报错中止。
pub(super) fn merge_base_proposals(
    entries: &[InboxEntry],
    current: &str,
) -> std::result::Result<String, String> {
    let baseline = entries
        .first()
        .and_then(InboxEntry::previous_content)
        .ok_or_else(|| mochi_i18n::text("app.file_approval.base_missing_original"))?;
    if !same_proposal_content(entries[0].path(), current, baseline) {
        return Err(mochi_i18n::text("app.file_approval.base_changed").into());
    }
    if entries.iter().any(|entry| {
        !entry
            .previous_content()
            .is_some_and(|text| same_proposal_content(entry.path(), text, baseline))
    }) {
        return Err(mochi_i18n::text("app.file_approval.base_baseline_mismatch").into());
    }
    let base = mochi_core::base::parse_base_document(baseline).map_err(|error| {
        mochi_i18n::message(
            "app.file_approval.base_original_invalid",
            &[("error", error.to_string())],
        )
    })?;
    let schema = base_schema_without_records(base.clone());
    let mut merged = base.clone();

    for entry in entries {
        let proposed = mochi_core::base::parse_base_document(
            entry
                .content()
                .ok_or_else(|| mochi_i18n::text("app.file_approval.base_missing_content"))?,
        )
        .map_err(|error| {
            mochi_i18n::message(
                "app.file_approval.base_proposal_invalid",
                &[("error", error.to_string())],
            )
        })?;
        if base_schema_without_records(proposed.clone()) != schema {
            return Err(mochi_i18n::text("app.file_approval.base_schema_changed").into());
        }
        for proposed_table in &proposed.tables {
            let base_table = base
                .tables
                .iter()
                .find(|table| table.id == proposed_table.id)
                .ok_or_else(|| mochi_i18n::text("app.file_approval.base_unknown_table"))?;
            let merged_table = merged
                .tables
                .iter_mut()
                .find(|table| table.id == proposed_table.id)
                .ok_or_else(|| mochi_i18n::text("app.file_approval.base_missing_table"))?;

            if base_table.records.iter().any(|record| {
                !proposed_table
                    .records
                    .iter()
                    .any(|item| item.id == record.id)
            }) {
                return Err(mochi_i18n::text("app.file_approval.base_deletes_not_merged").into());
            }
            for proposed_record in &proposed_table.records {
                let original = base_table
                    .records
                    .iter()
                    .find(|record| record.id == proposed_record.id);
                let Some(original) = original else {
                    match merged_table
                        .records
                        .iter()
                        .find(|record| record.id == proposed_record.id)
                    {
                        None => merged_table.records.push(proposed_record.clone()),
                        Some(existing) if existing == proposed_record => {}
                        Some(_) => {
                            return Err(mochi_i18n::message(
                                "app.file_approval.base_duplicate_new_record",
                                &[("record", proposed_record.id.clone())],
                            ));
                        }
                    }
                    continue;
                };
                if proposed_record == original {
                    continue;
                }
                if proposed_record.extra != original.extra {
                    return Err(mochi_i18n::message(
                        "app.file_approval.base_extra_changed",
                        &[("record", proposed_record.id.clone())],
                    ));
                }
                let merged_record = merged_table
                    .records
                    .iter_mut()
                    .find(|record| record.id == proposed_record.id)
                    .ok_or_else(|| mochi_i18n::text("app.file_approval.base_missing_record"))?;
                let mut field_ids = original.values.keys().cloned().collect::<Vec<_>>();
                for id in proposed_record.values.keys() {
                    if !field_ids.iter().any(|existing| existing == id) {
                        field_ids.push(id.clone());
                    }
                }
                for field_id in field_ids {
                    let old = original.values.get(&field_id);
                    let next = proposed_record.values.get(&field_id);
                    if old == next {
                        continue;
                    }
                    let accumulated = merged_record.values.get(&field_id);
                    if accumulated != old && accumulated != next {
                        return Err(mochi_i18n::message(
                            "app.file_approval.base_field_conflict",
                            &[
                                ("record", proposed_record.id.clone()),
                                ("field", field_id.clone()),
                            ],
                        ));
                    }
                    match next {
                        Some(value) => {
                            merged_record.values.insert(field_id, value.clone());
                        }
                        None => {
                            merged_record.values.remove(&field_id);
                        }
                    }
                }
            }
        }
    }
    mochi_core::base::serialize_base_document(&merged).map_err(|error| {
        mochi_i18n::message(
            "app.file_approval.base_serialize_failed",
            &[("error", error.to_string())],
        )
    })
}
