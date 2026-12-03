use super::*;
use crate::base::FieldType;

struct TempFolder(crate::test_support::TempWorkspace);

impl TempFolder {
    fn new(name: &str) -> Self {
        Self(crate::test_support::TempWorkspace::tagged(
            "mochi-folder-base",
            name,
        ))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

#[test]
fn folder_projection_discovers_notes_and_syncs_kanban_status_without_corrupting_yaml() {
    let dir = TempFolder::new("论文精读");
    fs::write(
        dir.path().join("Attention精读.md"),
        "---\n# 顶层精读注释不会丢失\nstatus: 在读\nrating: 5\nyear: 2017\ntags:\n  - Transformer\n  - NLP\ncustom_nested:\n  venue: NeurIPS\n---\n\n# Attention Is All You Need\n\n自注意力机制核心推导。\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("FlashAttention笔记.md"),
        "---\nstatus: 待读\nyear: 2022\n---\n\nIO 感知的分块软最大化。\n",
    )
    .unwrap();

    let (sidecar, mut doc) = ensure_folder_base_sidecar(dir.path()).unwrap();
    assert!(sidecar.is_file());
    assert_eq!(
        display_title_for_base_path(&sidecar).as_deref(),
        Some(dir.path().file_name().unwrap().to_str().unwrap())
    );

    let prev = doc.clone();
    let table = &doc.tables[0];
    assert_eq!(table.records.len(), 2);
    // 自动同时创建了「表格视图」与「看板视图」
    assert_eq!(table.views.len(), 2);
    assert!(table.views.iter().any(|v| v.view_type == ViewType::Board));
    // 自动推断出 year 为 Number 列
    let year_field = table.fields.iter().find(|f| f.name == "year").unwrap();
    assert_eq!(year_field.field_type, FieldType::Number);

    // 模拟在看板视图把《Attention精读.md》从「在读」拖到「已读完」，并把评分改为 4.8
    let status_field = table
        .fields
        .iter()
        .find(|f| frontmatter_key_of(f) == "status")
        .unwrap()
        .clone();
    let done_opt_id = status_field
        .options
        .iter()
        .find(|o| o.label == "已读完")
        .unwrap()
        .id
        .clone();
    let rating_field_id = table
        .fields
        .iter()
        .find(|f| frontmatter_key_of(f) == "rating")
        .unwrap()
        .id
        .clone();

    let attention_idx = doc.tables[0]
        .records
        .iter()
        .position(|r| {
            r.extra.get(SOURCE_FILE_KEY).and_then(Value::as_str) == Some("Attention精读.md")
        })
        .unwrap();
    doc.tables[0].records[attention_idx]
        .values
        .insert(status_field.id.clone(), Value::String(done_opt_id));
    doc.tables[0].records[attention_idx]
        .values
        .insert(rating_field_id, json!(4.8));

    let plan = plan_base_mutations_to_folder(dir.path(), &prev, &mut doc, |_| None);
    assert!(plan.renames.is_empty());
    assert_eq!(plan.writes.len(), 1);
    for (p, content) in &plan.writes {
        fs::write(p, content).unwrap();
    }

    let updated_md = fs::read_to_string(dir.path().join("Attention精读.md")).unwrap();
    assert!(updated_md.contains("# 顶层精读注释不会丢失"));
    assert!(updated_md.contains("status: 已读完"));
    assert!(updated_md.contains("rating: 4.8"));
    // 未修改的多行 tags 列表与 custom_nested 块保持不变
    assert!(updated_md.contains("  - Transformer\n  - NLP"));
    assert!(updated_md.contains("custom_nested:\n  venue: NeurIPS"));
    assert!(updated_md.contains("自注意力机制核心推导。"));

    // 模拟外部编辑器向该文件夹写入新 `.md` 文件，自动生成第 3 行并注册新状态选项
    fs::write(
        dir.path().join("DeepSeekMoE.md"),
        "---\nstatus: 重点复盘\nyear: 2024\n---\n\n专家混合路由分析。\n",
    )
    .unwrap();
    assert!(sync_folder_to_base_dir(dir.path(), &mut doc, |_| None));
    assert_eq!(doc.tables[0].records.len(), 3);
    assert!(serialize_base_document(&doc).is_ok());
}

#[test]
fn renaming_title_and_adding_row_and_editing_detail_body_roundtrip_cleanly() {
    let dir = TempFolder::new("读书记录");
    fs::write(
        dir.path().join("草稿.md"),
        "---\nstatus: 在读\n---\n\n旧正文。\n",
    )
    .unwrap();

    let (_, mut doc) = ensure_folder_base_sidecar(dir.path()).unwrap();
    let prev = doc.clone();
    let title_fid = doc.tables[0].fields[0].id.clone();
    let status_field = doc.tables[0].fields[1].clone();
    let reading_opt = status_field.options[1].id.clone();

    // 1) 修改第 1 行主标题 -> 触发磁盘文件重命名
    doc.tables[0].records[0].values.insert(
        title_fid.clone(),
        Value::String("深入理解计算机系统".into()),
    );
    // 2) 在表格里新建一行 -> 自动落盘新 `.md` 文件并写入 Frontmatter
    let mut new_rec = BaseRecord {
        id: create_id("rec"),
        values: Map::new(),
        extra: Map::new(),
    };
    new_rec
        .values
        .insert(title_fid, Value::String("设计数据密集型应用".into()));
    new_rec
        .values
        .insert(status_field.id.clone(), Value::String(reading_opt));
    doc.tables[0].records.push(new_rec);

    let plan = plan_base_mutations_to_folder(dir.path(), &prev, &mut doc, |_| None);
    assert_eq!(plan.renames.len(), 1);
    for (from, to) in &plan.renames {
        fs::rename(from, to).unwrap();
    }
    for (path, text) in &plan.writes {
        fs::write(path, text).unwrap();
    }
    assert!(!dir.path().join("草稿.md").exists());
    assert!(dir.path().join("深入理解计算机系统.md").exists());
    let ddia = fs::read_to_string(dir.path().join("设计数据密集型应用.md")).unwrap();
    assert!(ddia.contains("status: 在读"));
    assert!(ddia.contains("# 设计数据密集型应用"));

    // 3) 展开行详情在下半屏编辑正文，头部 YAML 属性完好保留
    let raw = fs::read_to_string(dir.path().join("深入理解计算机系统.md")).unwrap();
    let (_, body) = split_frontmatter_and_body(&raw);
    assert_eq!(body, "旧正文。\n");
    let merged = replace_markdown_body_preserving_frontmatter(
        &raw,
        "# 第三章 程序的机器级表示\n\n寄存器约定笔记。\n",
    );
    assert!(merged.starts_with("---\nstatus: 在读\n---\n\n# 第三章"));
}

#[test]
fn recursive_subfolders_and_non_markdown_files_sync_without_corrupting_binaries() {
    let dir = TempFolder::new("英语资料库");
    let vocab_dir = dir.path().join("词汇");
    let git_dir = dir.path().join(".git");
    fs::create_dir_all(&vocab_dir).unwrap();
    fs::create_dir_all(&git_dir).unwrap();

    fs::write(
        vocab_dir.join("高频词.md"),
        "---\nstatus: 在读\ntags: [核心词, 考研]\n---\n\n词汇正文。\n",
    )
    .unwrap();
    let pdf_bytes: &[u8] = b"%PDF-1.7\n\x93\x8c\x8b\x9e binary stream\n%%EOF\n";
    let pdf_path = dir.path().join("2024阅读真题.pdf");
    fs::write(&pdf_path, pdf_bytes).unwrap();
    let png_path = vocab_dir.join("词根导图.png");
    fs::write(&png_path, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();
    // Ignored files/folders must not appear as rows
    fs::write(git_dir.join("config"), "[core]").unwrap();
    fs::write(dir.path().join("2024阅读真题.pdf.backup"), b"bak").unwrap();

    let (sidecar, mut doc) = ensure_folder_base_sidecar(dir.path()).unwrap();
    let sources: Vec<String> = doc.tables[0]
        .records
        .iter()
        .filter_map(|r| {
            r.extra
                .get(SOURCE_FILE_KEY)
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(sources.len(), 3, "expected 3 user files, got {sources:?}");
    assert!(sources.contains(&"2024阅读真题.pdf".to_owned()));
    assert!(sources.contains(&"词汇/高频词.md".to_owned()));
    assert!(sources.contains(&"词汇/词根导图.png".to_owned()));

    // Verify record_note_path supports subfolder paths and rejects traversal
    let sub_idx = doc.tables[0]
        .records
        .iter()
        .position(|r| {
            r.extra.get(SOURCE_FILE_KEY).and_then(Value::as_str) == Some("词汇/高频词.md")
        })
        .unwrap();
    assert_eq!(
        record_note_path(&sidecar, &doc, sub_idx).unwrap(),
        vocab_dir.join("高频词.md")
    );
    assert!(is_folder_markdown_record(&doc, sub_idx));

    let pdf_idx = doc.tables[0]
        .records
        .iter()
        .position(|r| {
            r.extra.get(SOURCE_FILE_KEY).and_then(Value::as_str) == Some("2024阅读真题.pdf")
        })
        .unwrap();
    assert!(!is_folder_markdown_record(&doc, pdf_idx));
    assert!(!is_safe_relative_source_path("../escape.md"));
    assert!(!is_safe_relative_source_path("/abs.md"));
    assert!(!is_safe_relative_source_path("C:/abs.md"));

    // Updating status on PDF row and renaming subfolder Markdown row must NOT touch PDF bytes
    // and must rename subfolder note within its subfolder.
    let prev = doc.clone();
    let title_fid = doc.tables[0].fields[0].id.clone();
    let status_field = doc.tables[0].fields[1].clone();
    let done_opt = status_field.options[2].id.clone();
    doc.tables[0].records[pdf_idx]
        .values
        .insert(status_field.id.clone(), Value::String(done_opt.clone()));
    doc.tables[0].records[sub_idx]
        .values
        .insert(title_fid, Value::String("真题高频词".into()));

    let plan = plan_base_mutations_to_folder(dir.path(), &prev, &mut doc, |_| None);
    assert_eq!(plan.renames.len(), 1);
    assert!(
        plan.writes.is_empty(),
        "binary PDF must never be rewritten as YAML frontmatter"
    );
    for (from, to) in &plan.renames {
        fs::rename(from, to).unwrap();
    }
    assert!(vocab_dir.join("真题高频词.md").exists());
    assert_eq!(fs::read(&pdf_path).unwrap(), pdf_bytes);
    let _ = sync_folder_to_base_dir(dir.path(), &mut doc, |_| None);
    assert_eq!(
        doc.tables[0].records[pdf_idx].values.get(&status_field.id),
        Some(&Value::String(done_opt))
    );
}

#[test]
fn external_folder_binding_excludes_self_mcb_and_deduplicates_yaml_tags_and_date_ranges() {
    let workspace = TempFolder::new("ws");
    let tables_dir = workspace.path().join("汇总表");
    let target_dir = workspace.path().join("考研政治");
    fs::create_dir_all(&tables_dir).unwrap();
    fs::create_dir_all(&target_dir).unwrap();

    fs::write(
        target_dir.join("马原笔记.md"),
        "---\ntags: [政治, 政治, 马原]\nperiod: 2026-09-01..2026-09-05\n---\n\n唯物辩证法。\n",
    )
    .unwrap();

    // 1. Bind sibling folder from tables_dir
    let sib_mcb = tables_dir.join("政治总览.mcb");
    let sib_doc = build_folder_base_document_for(&tables_dir, &target_dir).unwrap();
    assert_eq!(
        sib_doc.extra[FOLDER_BINDING_KEY]["folder"].as_str(),
        Some("../考研政治")
    );
    assert_eq!(
        bound_folder_path(&sib_mcb, &sib_doc).unwrap(),
        normalized_existing_path(&target_dir)
    );
    // Duplicate YAML tags must not fail Base validation.
    assert!(serialize_base_document(&sib_doc).is_ok());

    // 2. When .mcb is placed inside target_dir itself, set_folder_base_self_file excludes it.
    let self_mcb = target_dir.join("本目录视图.mcb");
    let mut self_doc = build_folder_base_document_for(&target_dir, &target_dir).unwrap();
    set_folder_base_self_file(&self_mcb, &mut self_doc);
    fs::write(&self_mcb, serialize_base_document(&self_doc).unwrap()).unwrap();
    let _ = sync_folder_to_base_dir(&target_dir, &mut self_doc, |_| None);
    let srcs: Vec<&str> = self_doc.tables[0]
        .records
        .iter()
        .filter_map(|r| r.extra.get(SOURCE_FILE_KEY).and_then(Value::as_str))
        .collect();
    assert_eq!(srcs, vec!["马原笔记.md"]);

    // 3. Convert period to DateRange and verify Base 2-element array writes back cleanly to YAML
    let mut range_doc = self_doc.clone();
    let period_idx = range_doc.tables[0]
        .fields
        .iter()
        .position(|f| f.name == "period")
        .unwrap();
    let period_id = range_doc.tables[0].fields[period_idx].id.clone();
    crate::base::convert_base_field_type(
        &mut range_doc.tables[0],
        &period_id,
        FieldType::DateRange,
    )
    .unwrap();
    let before_range = range_doc.clone();
    range_doc.tables[0].records[0]
        .values
        .insert(period_id, json!(["2026-10-01T08:00", "2026-10-07T20:00"]));
    let plan = plan_base_mutations_to_folder(&target_dir, &before_range, &mut range_doc, |_| None);
    assert_eq!(plan.writes.len(), 1);
    assert!(plan.writes[0]
        .1
        .contains("period: 2026-10-01T08:00 ~ 2026-10-07T20:00"));
}

#[test]
fn duplicating_record_and_deleting_duplicate_never_deletes_original_disk_file() {
    let dir = TempFolder::new("副本保护");
    let orig_path = dir.path().join("核心纪要.md");
    fs::write(&orig_path, "---\nstatus: 在读\n---\n\n绝不能丢失的正文。\n").unwrap();

    let (_, mut doc) = ensure_folder_base_sidecar(dir.path()).unwrap();
    let title_fid = doc.tables[0].fields[0].id.clone();

    // 场景 A：规范的副本行为（剥离 sourceFile 并追加「 副本」）会创建独立的新 `.md`，删除副本只删副本文件
    let prev = doc.clone();
    let mut dup = doc.tables[0].records[0].clone();
    dup.id = create_id("rec");
    dup.extra.remove(SOURCE_FILE_KEY);
    dup.values
        .insert(title_fid.clone(), Value::String("核心纪要 副本".into()));
    doc.tables[0].records.push(dup);

    let create_plan = plan_base_mutations_to_folder(dir.path(), &prev, &mut doc, |_| None);
    assert_eq!(create_plan.writes.len(), 1);
    for (p, content) in &create_plan.writes {
        fs::write(p, content).unwrap();
    }
    let copy_path = dir.path().join("核心纪要 副本.md");
    assert!(copy_path.is_file());
    assert!(orig_path.is_file());

    let after_dup = doc.clone();
    doc.tables[0].records.pop();
    let del_plan = plan_base_mutations_to_folder(dir.path(), &after_dup, &mut doc, |_| None);
    assert_eq!(del_plan.deletes, vec![copy_path.clone()]);
    for p in &del_plan.deletes {
        fs::remove_file(p).unwrap();
    }
    assert!(orig_path.is_file(), "原文件必须完好无损");
    assert!(!copy_path.exists());

    // 场景 B：即使历史损坏数据中两条记录共享同一个 `sourceFile`，删除其中一条也不生成原文件的删除指令
    let mut legacy_dup = doc.tables[0].records[0].clone();
    legacy_dup.id = create_id("rec");
    doc.tables[0].records.push(legacy_dup);
    let shared_snapshot = doc.clone();
    doc.tables[0].records.pop();
    let shared_del_plan =
        plan_base_mutations_to_folder(dir.path(), &shared_snapshot, &mut doc, |_| None);
    assert!(
        shared_del_plan.deletes.is_empty(),
        "只要仍有存活记录引用核心纪要.md，绝不可发出删除计划: {:?}",
        shared_del_plan.deletes
    );
    assert!(orig_path.is_file());
}

#[test]
fn missing_title_column_recreates_file_name_field_without_hijacking_derived_or_frontmatter_fields()
{
    let dir = TempFolder::new("列保护");
    fs::write(
        dir.path().join("架构设计.md"),
        "---\nauthor: Example\n---\n\n正文。\n",
    )
    .unwrap();
    fs::write(dir.path().join("参考图.png"), b"\x89PNG\r\n\x1a\n").unwrap();

    let (_, mut doc) = ensure_folder_base_sidecar(dir.path()).unwrap();
    // 人为移除主标题列，把带 frontmatterKey 的自定义文本列与派生列留在最前面
    doc.tables[0].fields.retain(|f| !is_file_name_field(f));
    let sub_field = doc.tables[0]
        .fields
        .iter()
        .find(|f| is_derived_folder_field(f) && f.field_type == FieldType::Text)
        .cloned()
        .unwrap();
    doc.tables[0].fields.retain(|f| f.id != sub_field.id);
    doc.tables[0].fields.insert(0, sub_field.clone());

    let _ = sync_folder_to_base_dir(dir.path(), &mut doc, |_| None);
    assert!(is_file_name_field(&doc.tables[0].fields[0]));
    assert_eq!(doc.tables[0].fields[0].name, "标题");
    // 原先排在第 0 位的派生「子目录」列与 `author` 属性列均未被劫持为 fileName
    let restored_sub = doc.tables[0]
        .fields
        .iter()
        .find(|f| f.id == sub_field.id)
        .unwrap();
    assert!(is_derived_folder_field(restored_sub));
    assert!(!is_file_name_field(restored_sub));
    let author_field = doc.tables[0]
        .fields
        .iter()
        .find(|f| f.name == "author")
        .unwrap();
    assert!(!is_file_name_field(author_field));
    assert_eq!(
        author_field
            .extra
            .get(FRONTMATTER_KEY_ATTR)
            .and_then(Value::as_str),
        Some("author")
    );
}

#[test]
fn case_only_rename_and_new_untitled_row_h1_sync_cleanly() {
    let dir = TempFolder::new("大小写与标题同步");
    fs::write(dir.path().join("readme.md"), "# readme\n\n项目说明。\n").unwrap();

    let (_, mut doc) = ensure_folder_base_sidecar(dir.path()).unwrap();
    let title_fid = doc.tables[0].fields[0].id.clone();
    let status_fid = doc.tables[0].fields[1].id.clone();
    let reading_opt = doc.tables[0].fields[1].options[1].id.clone();

    // 1) 仅大小写重命名：`readme` -> `README`，在 Windows 大小写不敏感文件系统上绝不能追加 ` 2`
    let prev = doc.clone();
    doc.tables[0].records[0]
        .values
        .insert(title_fid.clone(), Value::String("README".into()));
    let rename_plan = plan_base_mutations_to_folder(dir.path(), &prev, &mut doc, |_| None);
    assert_eq!(rename_plan.renames.len(), 1);
    assert_eq!(rename_plan.renames[0].1, dir.path().join("README.md"));
    assert_eq!(
        doc.tables[0].records[0].values.get(&title_fid),
        Some(&Value::String("README".into()))
    );
    assert_eq!(
        doc.tables[0].records[0]
            .extra
            .get(SOURCE_FILE_KEY)
            .and_then(Value::as_str),
        Some("README.md")
    );

    // 2) 新建空白记录生成 `未命名笔记.md`（带 Frontmatter + `# 未命名笔记\n\n`），随后重命名时自动同步一级标题 H1
    let before_add = doc.clone();
    let mut new_rec = BaseRecord {
        id: create_id("rec"),
        values: Map::new(),
        extra: Map::new(),
    };
    new_rec
        .values
        .insert(status_fid, Value::String(reading_opt));
    doc.tables[0].records.push(new_rec);
    let add_plan = plan_base_mutations_to_folder(dir.path(), &before_add, &mut doc, |_| None);
    for (p, content) in &add_plan.writes {
        fs::write(p, content).unwrap();
    }
    assert!(dir.path().join("未命名笔记.md").is_file());

    let before_title = doc.clone();
    let new_idx = doc.tables[0].records.len() - 1;
    doc.tables[0].records[new_idx]
        .values
        .insert(title_fid, Value::String("2026年度复盘".into()));
    let title_plan = plan_base_mutations_to_folder(dir.path(), &before_title, &mut doc, |_| None);
    assert_eq!(title_plan.renames.len(), 1);
    assert_eq!(title_plan.writes.len(), 1);
    for (from, to) in &title_plan.renames {
        fs::rename(from, to).unwrap();
    }
    for (p, content) in &title_plan.writes {
        fs::write(p, content).unwrap();
    }
    let final_md = fs::read_to_string(dir.path().join("2026年度复盘.md")).unwrap();
    assert!(final_md.contains("status: 在读"));
    assert!(final_md.contains("# 2026年度复盘\n\n"));
    assert!(!final_md.contains("# 未命名笔记"));
}
