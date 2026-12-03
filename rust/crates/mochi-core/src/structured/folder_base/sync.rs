//! Folder-as-Base 双向同步与目录变更计划规划（`sync_folder_to_base_dir` 与 `plan_base_mutations_to_folder`）。

use super::*;

fn collect_folder_files_recursive(
    dir: &Path,
    rel_prefix: &str,
    depth: usize,
    exclude_rel_lower: Option<&str>,
    out: &mut Vec<String>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            if depth < MAX_SCAN_DEPTH && !should_skip_scan_dir(&name) {
                let child_prefix = if rel_prefix.is_empty() {
                    name
                } else {
                    format!("{rel_prefix}/{name}")
                };
                collect_folder_files_recursive(
                    &entry.path(),
                    &child_prefix,
                    depth + 1,
                    exclude_rel_lower,
                    out,
                );
            }
            continue;
        }
        if !ft.is_file() || should_skip_scan_file(&name) {
            continue;
        }
        let rel = if rel_prefix.is_empty() {
            name
        } else {
            format!("{rel_prefix}/{name}")
        };
        if exclude_rel_lower.is_some_and(|ex| rel.to_lowercase() == ex) {
            continue;
        }
        out.push(rel);
    }
}

pub(super) fn list_folder_files(folder: &Path, exclude_rel_lower: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
    collect_folder_files_recursive(folder, "", 0, exclude_rel_lower, &mut names);
    names.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    names
}

fn ensure_title_field_index(fields: &mut Vec<BaseField>) -> usize {
    if let Some(idx) = fields.iter().position(is_file_name_field) {
        return idx;
    }
    if let Some(first) = fields.first_mut() {
        if first.field_type == FieldType::Text
            && !is_derived_folder_field(first)
            && !first.extra.contains_key(FRONTMATTER_KEY_ATTR)
            && !first.extra.contains_key(FOLDER_ROLE_ATTR)
            && matches!(first.name.trim(), "标题" | "名称" | "Title" | "Name")
        {
            first.extra.insert(
                FOLDER_ROLE_ATTR.into(),
                Value::String(FILE_NAME_ROLE.into()),
            );
            return 0;
        }
    }
    let mut f_title = create_base_field(FieldType::Text, "标题");
    f_title.width = Some(240.0);
    f_title.extra.insert(
        FOLDER_ROLE_ATTR.into(),
        Value::String(FILE_NAME_ROLE.into()),
    );
    fields.insert(0, f_title);
    0
}

/// 方向 1（文件夹内文件 → 多维表格）：把目录及子目录内所有文件（含 Markdown Frontmatter 属性与非 Markdown 元信息）实时映射进 `doc`。
/// 返回 `true` 表示 `doc` 数据发生了变化。
pub fn sync_folder_to_base_dir(
    folder: &Path,
    doc: &mut BaseDocument,
    live_reader: impl Fn(&Path) -> Option<String>,
) -> bool {
    if !is_folder_base(doc) || !folder.is_dir() {
        return false;
    }
    let before = doc.clone();
    let exclude_rel_lower = doc
        .extra
        .get(FOLDER_BINDING_KEY)
        .and_then(Value::as_object)
        .and_then(|obj| obj.get(SELF_FILE_KEY))
        .and_then(Value::as_str)
        .map(|s| crate::paths::to_forward_slashes(s).to_lowercase());
    let Some(table) = active_table_mut(doc) else {
        return false;
    };

    let disk_files = list_folder_files(folder, exclude_rel_lower.as_deref());
    let has_sub_or_non_md = disk_files
        .iter()
        .any(|rel| rel.contains('/') || !is_markdown_rel_path(rel));
    if has_sub_or_non_md {
        if !table.fields.iter().any(is_file_kind_field) {
            table.fields.push(create_file_kind_field());
        }
        if !table.fields.iter().any(is_subfolder_field) {
            table.fields.push(create_subfolder_field());
        }
    }

    let title_idx = ensure_title_field_index(&mut table.fields);
    let title_field_id = table.fields[title_idx].id.clone();

    for (idx, field) in table.fields.iter_mut().enumerate() {
        if idx == title_idx || is_file_name_field(field) || is_derived_folder_field(field) {
            continue;
        }
        if matches!(
            field.field_type,
            FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula
        ) {
            continue;
        }
        if !field.extra.contains_key(FRONTMATTER_KEY_ATTR) {
            let key = frontmatter_key_of(field);
            field
                .extra
                .insert(FRONTMATTER_KEY_ATTR.into(), Value::String(key));
        }
    }

    let disk_set: HashSet<&str> = disk_files.iter().map(String::as_str).collect();

    let mut existing_by_file: HashMap<String, BaseRecord> = HashMap::new();
    let mut ordered_files: Vec<String> = Vec::new();
    for rec in table.records.drain(..) {
        if let Some(raw_src) = rec.extra.get(SOURCE_FILE_KEY).and_then(Value::as_str) {
            let src = crate::paths::to_forward_slashes(raw_src);
            if disk_set.contains(src.as_str()) && !existing_by_file.contains_key(&src) {
                ordered_files.push(src.clone());
                existing_by_file.insert(src, rec);
            }
        }
    }
    for name in &disk_files {
        if !existing_by_file.contains_key(name) {
            ordered_files.push(name.clone());
        }
    }

    let mut rebuilt = Vec::with_capacity(ordered_files.len());
    for rel_file in ordered_files {
        let path = rel_to_fs_path(folder, &rel_file);
        let is_md = is_markdown_rel_path(&rel_file);
        let spans = if is_md {
            let raw = live_reader(&path)
                .or_else(|| fs::read_to_string(&path).ok())
                .unwrap_or_default();
            let (fm_opt, _) = split_frontmatter_and_body(&raw);
            fm_opt
                .as_deref()
                .map(parse_frontmatter_spans)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let (parent_dir, stem, _) = split_rel_dir_stem_ext(&rel_file);
        let subfolder_display = if parent_dir.is_empty() {
            "/"
        } else {
            parent_dir
        };
        let (kind_label, kind_color) = file_kind_label_and_color(&rel_file);

        let mut record = existing_by_file
            .remove(&rel_file)
            .unwrap_or_else(|| BaseRecord {
                id: create_id("rec"),
                values: Map::new(),
                extra: Map::new(),
            });
        record
            .extra
            .insert(SOURCE_FILE_KEY.into(), Value::String(rel_file.clone()));

        if let Ok(meta) = fs::metadata(&path) {
            if let Ok(created) = meta.created() {
                let dt: chrono::DateTime<chrono::Local> = created.into();
                record.extra.insert(
                    "createdAt".into(),
                    Value::String(dt.format("%Y-%m-%dT%H:%M").to_string()),
                );
            }
            if let Ok(modified) = meta.modified() {
                let dt: chrono::DateTime<chrono::Local> = modified.into();
                record.extra.insert(
                    "updatedAt".into(),
                    Value::String(dt.format("%Y-%m-%dT%H:%M").to_string()),
                );
            }
        }

        let mut prev_values = std::mem::take(&mut record.values);
        let mut values = Map::new();
        values.insert(title_field_id.clone(), Value::String(stem.to_owned()));

        for (idx, field) in table.fields.iter_mut().enumerate() {
            if idx == title_idx {
                continue;
            }
            if is_file_kind_field(field) {
                let val = if field.field_type == FieldType::SingleSelect {
                    let opt_id = ensure_select_option_colored(field, kind_label, kind_color);
                    Value::String(opt_id)
                } else {
                    Value::String(kind_label.to_owned())
                };
                values.insert(field.id.clone(), val);
                continue;
            }
            if is_subfolder_field(field) {
                values.insert(
                    field.id.clone(),
                    Value::String(subfolder_display.to_owned()),
                );
                continue;
            }
            if matches!(
                field.field_type,
                FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula
            ) {
                continue;
            }
            if is_md {
                let fm_key = frontmatter_key_of(field);
                if let Some(span) = spans
                    .iter()
                    .find(|s| s.key == fm_key || s.key.eq_ignore_ascii_case(&fm_key))
                {
                    if let Some(val) = frontmatter_span_to_cell(field, span) {
                        values.insert(field.id.clone(), val);
                    }
                }
            } else if let Some(existing_val) = prev_values.remove(&field.id) {
                values.insert(field.id.clone(), existing_val);
            }
        }
        record.values = values;
        rebuilt.push(record);
    }

    table.records = rebuilt;
    !crate::base::same_document_content(&before, doc)
}

fn unique_rel_filename(
    folder: &Path,
    parent_dir: &str,
    desired_stem: &str,
    ext: &str,
    exclude_rel_lower: Option<&str>,
    reserved_lower: &mut HashSet<String>,
) -> (String, String) {
    let base_stem = sanitize_note_stem(desired_stem);
    for attempt in 1..1000usize {
        let stem = if attempt == 1 {
            base_stem.clone()
        } else {
            format!("{base_stem} {attempt}")
        };
        let candidate_rel = join_rel_path(parent_dir, &format!("{stem}{ext}"));
        let lower = candidate_rel.to_lowercase();
        let is_self_case_rename = exclude_rel_lower.is_some_and(|ex| ex == lower);
        let disk_conflict = !is_self_case_rename && rel_to_fs_path(folder, &candidate_rel).exists();
        if !reserved_lower.contains(&lower) && !disk_conflict {
            reserved_lower.insert(lower);
            return (stem, candidate_rel);
        }
    }
    let fallback_stem = format!("{base_stem}-{}", crate::paths::random_base36(4));
    let candidate_rel = join_rel_path(parent_dir, &format!("{fallback_stem}{ext}"));
    reserved_lower.insert(candidate_rel.to_lowercase());
    (fallback_stem, candidate_rel)
}

/// 方向 2（多维表格修改 → 文件夹内文件）：对比 `prev`（上次已同步快照）与 `next`（最新表格状态），
/// 生成重命名、Frontmatter 局部修补、新建笔记与删除文件计划，并修正 `next` 中的 `sourceFile` 元信息。
pub fn plan_base_mutations_to_folder(
    folder: &Path,
    prev: &BaseDocument,
    next: &mut BaseDocument,
    live_reader: impl Fn(&Path) -> Option<String>,
) -> FolderMutationPlan {
    let mut plan = FolderMutationPlan::default();
    if !is_folder_base(next) || !folder.is_dir() {
        return plan;
    }
    let prev_records: HashMap<&str, &BaseRecord> = active_table(prev)
        .map(|t| t.records.iter().map(|r| (r.id.as_str(), r)).collect())
        .unwrap_or_default();
    let prev_fields: HashMap<&str, &BaseField> = active_table(prev)
        .map(|t| t.fields.iter().map(|f| (f.id.as_str(), f)).collect())
        .unwrap_or_default();

    let Some(table) = active_table_mut(next) else {
        return plan;
    };
    let title_idx = ensure_title_field_index(&mut table.fields);
    let title_field_id = table.fields[title_idx].id.clone();

    for (idx, field) in table.fields.iter_mut().enumerate() {
        if idx != title_idx
            && !is_file_name_field(field)
            && !is_derived_folder_field(field)
            && !matches!(
                field.field_type,
                FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula
            )
            && !field.extra.contains_key(FRONTMATTER_KEY_ATTR)
        {
            let key = frontmatter_key_of(field);
            field
                .extra
                .insert(FRONTMATTER_KEY_ATTR.into(), Value::String(key));
        }
    }

    let mut source_counts_lower: HashMap<String, usize> = HashMap::new();
    for rec in &table.records {
        if let Some(src) = rec.extra.get(SOURCE_FILE_KEY).and_then(Value::as_str) {
            if is_safe_relative_source_path(src) {
                *source_counts_lower
                    .entry(crate::paths::to_forward_slashes(src).to_lowercase())
                    .or_insert(0) += 1;
            }
        }
    }

    let next_ids: HashSet<&str> = table.records.iter().map(|r| r.id.as_str()).collect();
    let mut planned_deletes_lower: HashSet<String> = HashSet::new();
    for (old_id, old_rec) in &prev_records {
        if !next_ids.contains(old_id) {
            if let Some(src) = old_rec.extra.get(SOURCE_FILE_KEY).and_then(Value::as_str) {
                if is_safe_relative_source_path(src) {
                    let norm_lower = crate::paths::to_forward_slashes(src).to_lowercase();
                    if !source_counts_lower.contains_key(&norm_lower)
                        && planned_deletes_lower.insert(norm_lower)
                    {
                        let target = rel_to_fs_path(folder, src);
                        if target.is_file() {
                            plan.deletes.push(target);
                        }
                    }
                }
            }
        }
    }

    let mut reserved_lower: HashSet<String> = source_counts_lower.keys().cloned().collect();

    let mut kind_updates: Vec<(usize, String, OptionColor)> = Vec::new();
    let mut subfolder_updates: Vec<(usize, String)> = Vec::new();
    let fields_snapshot = table.fields.clone();

    for (rec_idx, rec) in table.records.iter_mut().enumerate() {
        let desired_title = rec
            .values
            .get(&title_field_id)
            .map(|v| format_cell_value(&fields_snapshot[title_idx], v))
            .unwrap_or_default();

        let prev_rec = prev_records.get(rec.id.as_str()).copied();
        let existing_src = rec
            .extra
            .get(SOURCE_FILE_KEY)
            .and_then(Value::as_str)
            .filter(|s| is_safe_relative_source_path(s))
            .map(crate::paths::to_forward_slashes);

        if let Some(src) = existing_src {
            let (parent_dir, old_stem, ext) = split_rel_dir_stem_ext(&src);
            let old_path = rel_to_fs_path(folder, &src);
            let mut final_path = old_path.clone();
            let mut final_rel = src.clone();
            let mut renamed_stem: Option<String> = None;
            let sanitized_desired = sanitize_note_stem(if desired_title.trim().is_empty() {
                old_stem
            } else {
                &desired_title
            });

            if sanitized_desired != old_stem {
                let src_lower = src.to_lowercase();
                let shared_by_others =
                    source_counts_lower.get(&src_lower).copied().unwrap_or(0) > 1;
                if !shared_by_others {
                    reserved_lower.remove(&src_lower);
                } else if let Some(cnt) = source_counts_lower.get_mut(&src_lower) {
                    *cnt -= 1;
                }
                let exclude_self = (!shared_by_others).then_some(src_lower.as_str());
                let (final_stem, new_rel) = unique_rel_filename(
                    folder,
                    parent_dir,
                    &sanitized_desired,
                    ext,
                    exclude_self,
                    &mut reserved_lower,
                );
                final_path = rel_to_fs_path(folder, &new_rel);
                final_rel = new_rel.clone();
                rec.extra
                    .insert(SOURCE_FILE_KEY.into(), Value::String(new_rel));
                rec.values
                    .insert(title_field_id.clone(), Value::String(final_stem.clone()));
                renamed_stem = Some(final_stem);
                if old_path != final_path {
                    plan.renames.push((old_path.clone(), final_path.clone()));
                }
            } else {
                rec.values
                    .insert(title_field_id.clone(), Value::String(old_stem.to_owned()));
            }

            let (kind_label, kind_color) = file_kind_label_and_color(&final_rel);
            kind_updates.push((rec_idx, kind_label.into(), kind_color));
            subfolder_updates.push((
                rec_idx,
                if parent_dir.is_empty() {
                    "/".into()
                } else {
                    parent_dir.to_owned()
                },
            ));

            if is_markdown_rel_path(&final_rel) {
                let mut updates: Vec<(String, Option<FrontmatterPatchValue>)> = Vec::new();
                for (idx, field) in fields_snapshot.iter().enumerate() {
                    if idx == title_idx
                        || is_file_name_field(field)
                        || is_derived_folder_field(field)
                        || matches!(
                            field.field_type,
                            FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula
                        )
                    {
                        continue;
                    }
                    let next_patch = cell_to_frontmatter_patch(field, rec.values.get(&field.id));
                    let prev_patch = prev_rec.and_then(|pr| {
                        let pf = prev_fields.get(field.id.as_str()).copied().unwrap_or(field);
                        cell_to_frontmatter_patch(pf, pr.values.get(&field.id))
                    });
                    if next_patch != prev_patch {
                        updates.push((frontmatter_key_of(field), next_patch));
                    }
                }

                let should_check_untitled_h1 = renamed_stem.is_some()
                    && (old_stem == "未命名笔记" || old_stem.starts_with("未命名笔记 "));
                if !updates.is_empty() || should_check_untitled_h1 {
                    let current_raw = live_reader(&old_path)
                        .or_else(|| fs::read_to_string(&old_path).ok())
                        .or_else(|| fs::read_to_string(&final_path).ok())
                        .unwrap_or_default();
                    let base_raw = if let Some(new_stem) =
                        renamed_stem.as_deref().filter(|_| should_check_untitled_h1)
                    {
                        let (_, body) = split_frontmatter_and_body(&current_raw);
                        if body.trim() == format!("# {old_stem}") {
                            replace_markdown_body_preserving_frontmatter(
                                &current_raw,
                                &format!("# {new_stem}\n\n"),
                            )
                        } else {
                            current_raw.clone()
                        }
                    } else {
                        current_raw.clone()
                    };
                    let patched = patch_frontmatter_properties(&base_raw, &updates);
                    if patched != current_raw {
                        plan.writes.push((final_path, patched));
                    }
                }
            }
        } else {
            let (final_stem, new_rel) =
                unique_rel_filename(folder, "", &desired_title, ".md", None, &mut reserved_lower);
            rec.extra
                .insert(SOURCE_FILE_KEY.into(), Value::String(new_rel.clone()));
            rec.values
                .insert(title_field_id.clone(), Value::String(final_stem.clone()));
            kind_updates.push((rec_idx, "笔记".into(), OptionColor::Blue));
            subfolder_updates.push((rec_idx, "/".into()));

            let mut updates: Vec<(String, Option<FrontmatterPatchValue>)> = Vec::new();
            for (idx, field) in fields_snapshot.iter().enumerate() {
                if idx == title_idx
                    || is_file_name_field(field)
                    || is_derived_folder_field(field)
                    || matches!(
                        field.field_type,
                        FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula
                    )
                {
                    continue;
                }
                if let Some(patch) = cell_to_frontmatter_patch(field, rec.values.get(&field.id)) {
                    updates.push((frontmatter_key_of(field), Some(patch)));
                }
            }
            let initial_body = format!("# {final_stem}\n\n");
            let content = patch_frontmatter_properties(&initial_body, &updates);
            plan.writes
                .push((rel_to_fs_path(folder, &new_rel), content));
        }
    }

    if let Some(kind_field_idx) = table.fields.iter().position(is_file_kind_field) {
        for (rec_idx, label, color) in kind_updates {
            let val = if table.fields[kind_field_idx].field_type == FieldType::SingleSelect {
                let opt_id =
                    ensure_select_option_colored(&mut table.fields[kind_field_idx], &label, color);
                Value::String(opt_id)
            } else {
                Value::String(label)
            };
            let fid = table.fields[kind_field_idx].id.clone();
            if let Some(rec) = table.records.get_mut(rec_idx) {
                rec.values.insert(fid, val);
            }
        }
    }
    if let Some(sub_field_idx) = table.fields.iter().position(is_subfolder_field) {
        let fid = table.fields[sub_field_idx].id.clone();
        for (rec_idx, sub) in subfolder_updates {
            if let Some(rec) = table.records.get_mut(rec_idx) {
                rec.values.insert(fid.clone(), Value::String(sub));
            }
        }
    }

    plan
}
