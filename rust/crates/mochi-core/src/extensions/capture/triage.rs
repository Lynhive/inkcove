//! 收件箱多元归档（指定日期待办、今日日记追加、多维表格追加）与 AI 批量智能分拣核心。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{derive_title, CaptureItem, CaptureService};
use crate::agenda::{AgendaStore, Source, Task, TaskDraft};
use crate::ai::permission::AiPermissionService;
use crate::base::{self, BaseDocument, BaseField, BaseRecord, FieldType};
use crate::files::FileService;
use crate::templates::TemplateService;

const MAX_TRIAGE_FOLDERS: usize = 80;
const MAX_TRIAGE_BASES: usize = 30;
const MAX_WALK_DEPTH: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TriageTarget {
    ArchiveFolder { rel_path: String },
    AppendJournal,
    AppendBase { rel_path: String },
    ScheduleTask { date: String, title: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriageSuggestion {
    pub item_id: String,
    pub target: TriageTarget,
    pub reason: String,
    pub selected: bool,
}

/// 将收件箱条目转为指定日期（`YYYY-MM-DD`，可选）的待办任务，并标记条目为已归档。
pub fn convert_to_task_on_date(
    capture: &CaptureService,
    item_id: &str,
    agenda: &AgendaStore,
    target_date: Option<&str>,
    custom_title: Option<&str>,
) -> Result<Task> {
    let date = match target_date.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let parsed = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                .with_context(|| format!("无效的目标日期（需 YYYY-MM-DD）: {raw}"))?;
            Some(parsed.format("%Y-%m-%d").to_string())
        }
        None => None,
    };

    let item = capture
        .list_items("all")
        .into_iter()
        .find(|i| i.id == item_id)
        .with_context(|| format!("未找到条目: {item_id}"))?;

    let title = custom_title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| derive_title(&item.content));

    let note = if item.content.trim() != title {
        item.content.clone()
    } else {
        String::new()
    };

    let (id, _) = agenda.mutate(Source::User, |ed| {
        ed.create_task(TaskDraft {
            title,
            note,
            planned_for: date.clone(),
            due: date,
            source: "收件箱".into(),
            ..Default::default()
        })
    })?;

    capture.update(item_id, None, Some("archived"), Some(None))?;
    agenda
        .load()?
        .task(&id)
        .cloned()
        .context("新建的任务没有落盘")
}

/// 解析指定日期的日记路径（兼容遗留 `知识库/日记/` 及 `.mc` 扩展名，默认落至 `<workspace>/日记/YYYY-MM-DD.md`）。
pub fn resolve_daily_note_path(workspace: &Path, date: NaiveDate) -> PathBuf {
    resolve_daily_note_path_with_extension(workspace, date, ".md")
}

/// 复用现有日记；仅在尚未创建时应用新笔记格式。
pub fn resolve_daily_note_path_with_extension(
    workspace: &Path,
    date: NaiveDate,
    extension: &str,
) -> PathBuf {
    let stem = date.format("%Y-%m-%d").to_string();
    let candidates = [
        workspace.join("日记").join(format!("{stem}.md")),
        workspace.join("日记").join(format!("{stem}.mc")),
        workspace.join("知识库/日记").join(format!("{stem}.md")),
        workspace.join("知识库/日记").join(format!("{stem}.mc")),
    ];
    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }
    workspace.join("日记").join(format!(
        "{stem}{}",
        if extension == ".mc" { ".mc" } else { ".md" }
    ))
}

/// 格式化单条收件箱记录为日记追加片段（供落盘或直接追加到已打开的脏编辑器缓冲区）。
pub fn format_journal_entry(item: &CaptureItem, now_hm: &str) -> String {
    let trimmed = item.content.trim();
    let clip_url = item
        .web_clip
        .as_ref()
        .map(|c| c.url.trim())
        .filter(|u| !u.is_empty() && !trimmed.contains(*u));

    if !trimmed.contains('\n') && clip_url.is_none() {
        return format!("\n- [{now_hm}] {trimmed}\n");
    }

    let title = derive_title(trimmed);
    let mut lines = trimmed.lines();
    let first_non_empty = lines.by_ref().find(|l| !l.trim().is_empty()).unwrap_or("");
    let remainder = lines.collect::<Vec<_>>().join("\n");
    let remainder_trimmed = remainder.trim();

    let mut body = if !remainder_trimmed.is_empty()
        && derive_title(first_non_empty) == title
        && !title.ends_with('…')
    {
        remainder_trimmed.to_owned()
    } else {
        trimmed.to_owned()
    };
    if let Some(url) = clip_url {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&format!("> 来源：{url}"));
    }
    format!("\n### {now_hm} {title}\n\n{body}\n")
}

/// 将收件箱条目格式化并整洁地追加到现有日记正文中。
pub fn append_item_to_journal_text(
    existing_journal: &str,
    item: &CaptureItem,
    now_hm: &str,
) -> String {
    let entry = format_journal_entry(item, now_hm);
    if existing_journal.trim().is_empty() {
        return entry.trim_start_matches('\n').to_owned();
    }
    let base = existing_journal.trim_end_matches(['\r', '\n']);
    let last_is_bullet = base
        .lines()
        .last()
        .is_some_and(|line| line.trim_start().starts_with("- ["));
    if last_is_bullet && entry.starts_with("\n- [") {
        format!("{base}{entry}")
    } else {
        format!("{base}\n{entry}")
    }
}

/// 将收件箱条目追加到指定日期的日记（若不存在则按日记模板初始化），并标记条目为已归档。
pub fn archive_to_journal(
    capture: &CaptureService,
    workspace: &Path,
    item_id: &str,
    date: NaiveDate,
) -> Result<PathBuf> {
    archive_to_journal_with_extension(capture, workspace, item_id, date, ".md")
}

pub fn archive_to_journal_with_extension(
    capture: &CaptureService,
    workspace: &Path,
    item_id: &str,
    date: NaiveDate,
    extension: &str,
) -> Result<PathBuf> {
    let item = capture
        .list_items("all")
        .into_iter()
        .find(|i| i.id == item_id)
        .with_context(|| format!("未找到条目: {item_id}"))?;

    let journal_path = resolve_daily_note_path_with_extension(workspace, date, extension);
    let existing = if journal_path.exists() {
        std::fs::read_to_string(&journal_path)
            .with_context(|| format!("无法读取日记: {}", journal_path.display()))?
    } else {
        TemplateService::new(workspace).render_daily_note(date)
    };

    let now_hm = chrono::Local::now().format("%H:%M").to_string();
    let updated = append_item_to_journal_text(&existing, &item, &now_hm);
    FileService::new().write_file_safe(&journal_path, &updated)?;

    capture.update(
        item_id,
        None,
        Some("archived"),
        Some(Some(journal_path.to_string_lossy().into_owned())),
    )?;
    Ok(journal_path)
}

fn is_creation_date_field_name(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "日期"
            | "创建时间"
            | "创建日期"
            | "收集日期"
            | "归档日期"
            | "date"
            | "created"
            | "createdat"
            | "created_at"
            | "created at"
    )
}

/// 向内存中的 `BaseDocument` 活动表（或首张表）追加一行收件箱记录，返回新记录 ID。
/// 独立暴露此函数以便 UI 对已打开的未保存 `.mcb` 标签页直接变更内存模型。
pub fn append_record_to_base_doc(doc: &mut BaseDocument, item: &CaptureItem) -> Result<String> {
    let active_id = doc.active_table_id.clone();
    let table_idx = active_id
        .as_deref()
        .and_then(|id| doc.tables.iter().position(|t| t.id == id))
        .unwrap_or(0);
    let table = doc
        .tables
        .get_mut(table_idx)
        .context("多维表格中没有数据表")?;

    let text_field_ids: Vec<String> = table
        .fields
        .iter()
        .filter(|f| f.field_type == FieldType::Text)
        .map(|f| f.id.clone())
        .collect();

    let mut values = Map::new();
    if text_field_ids.len() >= 2 {
        values.insert(
            text_field_ids[0].clone(),
            Value::String(derive_title(&item.content)),
        );
        values.insert(
            text_field_ids[1].clone(),
            Value::String(item.content.clone()),
        );
    } else if text_field_ids.len() == 1 {
        values.insert(
            text_field_ids[0].clone(),
            Value::String(item.content.clone()),
        );
    } else {
        let new_field = BaseField {
            id: base::create_id("field"),
            name: "内容".into(),
            field_type: FieldType::Text,
            width: Some(260.0),
            ..Default::default()
        };
        let field_id = new_field.id.clone();
        table.fields.push(new_field);
        values.insert(field_id, Value::String(item.content.clone()));
    }

    if let Some(url) = item
        .web_clip
        .as_ref()
        .map(|c| c.url.trim())
        .filter(|u| !u.is_empty())
    {
        if let Some(url_field) = table.fields.iter().find(|f| f.field_type == FieldType::Url) {
            values.insert(url_field.id.clone(), Value::String(url.to_owned()));
        }
    }

    if let Some(date_field) = table
        .fields
        .iter()
        .find(|f| f.field_type == FieldType::Date && is_creation_date_field_name(&f.name))
    {
        let today = chrono::Local::now()
            .date_naive()
            .format("%Y-%m-%d")
            .to_string();
        values.insert(date_field.id.clone(), Value::String(today));
    }

    let record_id = base::create_id("record");
    let mut record = BaseRecord {
        id: record_id.clone(),
        values,
        extra: Map::new(),
    };
    base::touch_record_created(&mut record);
    table.records.push(record);
    Ok(record_id)
}

/// 将收件箱条目写入磁盘上的 `.mcb` 多维表格文件并标记已归档，返回新建的记录 ID。
pub fn archive_to_base(capture: &CaptureService, item_id: &str, mcb_path: &Path) -> Result<String> {
    let item = capture
        .list_items("all")
        .into_iter()
        .find(|i| i.id == item_id)
        .with_context(|| format!("未找到条目: {item_id}"))?;

    let record_id = {
        let _gate = crate::base_automation::MUTATION_GATE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let raw = std::fs::read_to_string(mcb_path)
            .with_context(|| format!("无法读取多维表格: {}", mcb_path.display()))?;
        let mut doc = base::parse_base_document(&raw)?;
        let record_id = append_record_to_base_doc(&mut doc, &item)?;
        let serialized = base::serialize_base_document(&doc)?;
        FileService::new().write_file_safe(mcb_path, &serialized)?;
        record_id
    };

    capture.update(
        item_id,
        None,
        Some("archived"),
        Some(Some(mcb_path.to_string_lossy().into_owned())),
    )?;
    Ok(record_id)
}

/// 扫描工作区可见的知识库文件夹（最多 80 个，深度 <= 3）与 `.mcb` 多维表文件（最多 30 个），
/// 严格遵守 `AiPermissionService::is_path_visible`。
pub fn collect_triage_workspace_targets(
    workspace: &Path,
    library_roots: &[(String, PathBuf)],
) -> (Vec<String>, Vec<String>) {
    let perms = AiPermissionService::new(workspace);
    let mut folders = Vec::new();
    let mut folder_seen = HashSet::new();
    let mut bases = Vec::new();
    let mut base_seen = HashSet::new();

    let roots: Vec<PathBuf> = if library_roots.is_empty() {
        vec![workspace.to_path_buf()]
    } else {
        library_roots
            .iter()
            .map(|(_, p)| {
                if p.is_absolute() {
                    p.clone()
                } else {
                    workspace.join(p)
                }
            })
            .collect()
    };

    for root in roots {
        if !root.is_dir() || !perms.is_path_visible(&root.to_string_lossy()) {
            continue;
        }
        if root != workspace {
            if let Some(rel) = workspace_rel_posix(workspace, &root) {
                if folders.len() < MAX_TRIAGE_FOLDERS && folder_seen.insert(rel.to_lowercase()) {
                    folders.push(rel);
                }
            }
        }
        walk_triage_dir(
            workspace,
            &root,
            1,
            &perms,
            &mut folders,
            &mut folder_seen,
            &mut bases,
            &mut base_seen,
        );
    }

    (folders, bases)
}

#[allow(clippy::too_many_arguments)]
fn walk_triage_dir(
    workspace: &Path,
    dir: &Path,
    depth: usize,
    perms: &AiPermissionService,
    folders: &mut Vec<String>,
    folder_seen: &mut HashSet<String>,
    bases: &mut Vec<String>,
    base_seen: &mut HashSet<String>,
) {
    if depth > MAX_WALK_DEPTH
        || (folders.len() >= MAX_TRIAGE_FOLDERS && bases.len() >= MAX_TRIAGE_BASES)
    {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read_dir.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.')
            || matches!(name_str.as_ref(), "node_modules" | "target" | "__pycache__")
        {
            continue;
        }
        let path = entry.path();
        if !perms.is_path_visible(&path.to_string_lossy()) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            if let Some(rel) = workspace_rel_posix(workspace, &path) {
                if folders.len() < MAX_TRIAGE_FOLDERS && folder_seen.insert(rel.to_lowercase()) {
                    folders.push(rel);
                }
            }
            if depth < MAX_WALK_DEPTH {
                walk_triage_dir(
                    workspace,
                    &path,
                    depth + 1,
                    perms,
                    folders,
                    folder_seen,
                    bases,
                    base_seen,
                );
            }
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mcb"))
        {
            if let Some(rel) = workspace_rel_posix(workspace, &path) {
                if bases.len() < MAX_TRIAGE_BASES && base_seen.insert(rel.to_lowercase()) {
                    bases.push(rel);
                }
            }
        }
    }
}

fn workspace_rel_posix(workspace: &Path, target: &Path) -> Option<String> {
    let rel = target.strip_prefix(workspace).ok()?;
    let posix = crate::paths::forward_slash_path(rel);
    let trimmed = posix.trim_matches('/');
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// 构造收件箱 AI 批量分拣的 `(system_prompt, user_prompt)`。
pub fn build_triage_prompts(
    items: &[CaptureItem],
    folders: &[String],
    bases: &[String],
    today: NaiveDate,
) -> (String, String) {
    let system_prompt = "\
你是Inkcove收件箱智能分拣助手。请根据每条收件箱内容、可选文件夹与多维表（.mcb），为每条记录推荐最合适的去向。\n\
必须且只能输出一个合法 JSON 数组，不要输出 Markdown 代码块以外的任何解释文字。数组元素结构固定为：\n\
{\n\
  \"itemId\": \"条目原始 id\",\n\
  \"action\": \"archive_folder\" | \"append_journal\" | \"append_base\" | \"schedule_task\",\n\
  \"targetPath\": \"当 action 为 archive_folder 时必须从给定 folders 中原样选取；为 append_base 时必须从给定 bases 中原样选取；否则填 \\\"\\\"\",\n\
  \"targetDate\": \"当 action 为 schedule_task 时填 YYYY-MM-DD（默认今日或内容提及的日期）；否则填 \\\"\\\"\",\n\
  \"taskTitle\": \"当 action 为 schedule_task 时填精炼可执行的待办标题；否则填 \\\"\\\"\",\n\
  \"reason\": \"不超过 24 字的简短分拣理由\"\n\
}\n\
分拣准则：\n\
1. 明确待办、提醒、采购、截止事项 -> \"schedule_task\"。\n\
2. 随感、情绪记录、碎片日常状态 -> \"append_journal\"。\n\
3. 结构化清单（书影音、网址收藏、项目台账等）且 bases 中有匹配表格 -> \"append_base\"。\n\
4. 知识笔记、长文草稿、网页剪藏或参考资料 -> \"archive_folder\"（若 folders 为空则退回 \"append_journal\"）。"
        .to_owned();

    let compact_items: Vec<Value> = items
        .iter()
        .map(|item| {
            let preview: String = crate::text_util::truncate_chars(&item.content, 600).to_owned();
            let mut obj = json!({
                "id": item.id,
                "title": derive_title(&item.content),
                "content": preview,
                "source": item.source,
            });
            if let Some(clip) = &item.web_clip {
                if !clip.url.trim().is_empty() {
                    obj["url"] = Value::String(clip.url.clone());
                }
            }
            obj
        })
        .collect();

    let payload = json!({
        "today": today.format("%Y-%m-%d").to_string(),
        "folders": folders,
        "bases": bases,
        "items": compact_items,
    });
    let user_prompt =
        serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    (system_prompt, user_prompt)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawTriageEntry {
    #[serde(alias = "item_id", alias = "id")]
    item_id: String,
    action: String,
    #[serde(alias = "target_path", alias = "path")]
    target_path: Option<String>,
    #[serde(alias = "target_date", alias = "date")]
    target_date: Option<String>,
    #[serde(alias = "task_title", alias = "title")]
    task_title: Option<String>,
    reason: Option<String>,
}

fn extract_json_array_slice(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    let unfenced = if let Some(after_open) = trimmed.strip_prefix("```") {
        let after_lang = after_open
            .find('\n')
            .map(|idx| &after_open[idx + 1..])
            .unwrap_or(after_open);
        after_lang
            .rfind("```")
            .map(|end| &after_lang[..end])
            .unwrap_or(after_lang)
            .trim()
    } else {
        trimmed
    };
    let start = unfenced
        .find('[')
        .context("AI 分拣响应中未找到 JSON 数组起始符号 '['")?;
    let end = unfenced
        .rfind(']')
        .filter(|&e| e >= start)
        .context("AI 分拣响应中未找到 JSON 数组结束符号 ']'")?;
    Ok(&unfenced[start..=end])
}

fn has_unsafe_path_syntax(raw: &str) -> bool {
    let normalized = crate::paths::to_forward_slashes(raw);
    let trimmed = normalized.trim();
    if trimmed.contains(':') || trimmed.chars().any(char::is_control) {
        return true;
    }
    trimmed.split('/').any(|seg| seg == "..")
}

fn normalize_clean_rel_path(raw: &str) -> Option<String> {
    if has_unsafe_path_syntax(raw) {
        return None;
    }
    let normalized = crate::paths::to_forward_slashes(raw);
    let parts: Vec<&str> = normalized
        .trim()
        .trim_matches('/')
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// 解析并校验 AI 返回的分拣 JSON，过滤未知/重复条目，拦截路径穿越，并对日期与目录做安全兜底。
pub fn parse_and_validate_triage(
    raw_response: &str,
    items: &[CaptureItem],
    valid_folders: &[String],
    valid_bases: &[String],
    today: NaiveDate,
) -> Result<Vec<TriageSuggestion>> {
    let json_slice = extract_json_array_slice(raw_response)?;
    let entries: Vec<RawTriageEntry> =
        serde_json::from_str(json_slice).context("无法解析 AI 分拣返回的 JSON 数组")?;

    let item_map: HashMap<&str, &CaptureItem> = items.iter().map(|i| (i.id.as_str(), i)).collect();

    let mut folder_lookup: HashMap<String, String> = HashMap::new();
    for folder in valid_folders {
        if let Some(norm) = normalize_clean_rel_path(folder) {
            folder_lookup
                .entry(norm.to_lowercase())
                .or_insert_with(|| norm.clone());
        }
    }
    let fallback_folder: Option<String> = valid_folders
        .iter()
        .find_map(|f| normalize_clean_rel_path(f));

    let mut base_lookup: HashMap<String, String> = HashMap::new();
    for base_path in valid_bases {
        if let Some(norm) = normalize_clean_rel_path(base_path) {
            base_lookup
                .entry(norm.to_lowercase())
                .or_insert_with(|| norm.clone());
        }
    }

    let today_str = today.format("%Y-%m-%d").to_string();
    let mut seen_ids = HashSet::new();
    let mut suggestions = Vec::new();

    for entry in entries {
        let id = entry.item_id.trim();
        let Some(&item) = item_map.get(id) else {
            continue;
        };
        if !seen_ids.insert(item.id.clone()) {
            continue;
        }

        let action = entry.action.trim().to_ascii_lowercase();
        let target = match action.as_str() {
            "archive_folder" | "folder" | "archive" | "note" => {
                let raw_target = entry.target_path.as_deref().unwrap_or("");
                if has_unsafe_path_syntax(raw_target) {
                    continue;
                }
                let matched = normalize_clean_rel_path(raw_target)
                    .and_then(|norm| folder_lookup.get(&norm.to_lowercase()).cloned())
                    .or_else(|| fallback_folder.clone());
                match matched {
                    Some(rel_path) => TriageTarget::ArchiveFolder { rel_path },
                    None => TriageTarget::AppendJournal,
                }
            }
            "append_base" | "base" => {
                let raw_target = entry.target_path.as_deref().unwrap_or("");
                if has_unsafe_path_syntax(raw_target) {
                    continue;
                }
                let Some(norm) = normalize_clean_rel_path(raw_target) else {
                    continue;
                };
                let Some(rel_path) = base_lookup.get(&norm.to_lowercase()).cloned() else {
                    continue;
                };
                TriageTarget::AppendBase { rel_path }
            }
            "append_journal" | "journal" | "daily_note" => TriageTarget::AppendJournal,
            "schedule_task" | "task" | "todo" => {
                let date = entry
                    .target_date
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| today_str.clone());
                let title = entry
                    .task_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| derive_title(&item.content));
                TriageTarget::ScheduleTask { date, title }
            }
            _ => continue,
        };

        let reason = entry
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .unwrap_or("AI 智能分拣建议")
            .to_owned();

        suggestions.push(TriageSuggestion {
            item_id: item.id.clone(),
            target,
            reason,
            selected: true,
        });
    }

    Ok(suggestions)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempWorkspace(crate::test_support::TempWorkspace);
    impl TempWorkspace {
        fn new(tag: &str) -> Self {
            Self(crate::test_support::TempWorkspace::tagged(
                "mochi-triage",
                tag,
            ))
        }
    }

    #[test]
    fn daily_notes_follow_new_format_but_reuse_existing_notes() {
        let ws = TempWorkspace::new("journal-format");
        let date = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let enhanced = ws.0.join("日记/2026-11-20.mc");
        assert_eq!(
            resolve_daily_note_path_with_extension(&ws.0, date, ".mc"),
            enhanced
        );
        let capture = CaptureService::new(&ws.0);
        let first = capture.add("第一条记录", "app").unwrap().unwrap();
        assert_eq!(
            archive_to_journal_with_extension(&capture, &ws.0, &first.id, date, ".mc").unwrap(),
            enhanced
        );
        assert_eq!(
            resolve_daily_note_path_with_extension(&ws.0, date, ".md"),
            enhanced
        );
        assert!(!ws.0.join("日记/2026-11-20.md").exists());
        let second = capture.add("第二条记录", "app").unwrap().unwrap();
        assert_eq!(
            archive_to_journal(&capture, &ws.0, &second.id, date).unwrap(),
            enhanced
        );
        let text = std::fs::read_to_string(&enhanced).unwrap();
        assert!(text.contains("第一条记录") && text.contains("第二条记录"));
    }

    #[test]
    fn archive_to_journal_creates_from_template_appends_and_marks_archived() {
        let ws = TempWorkspace::new("journal");
        let capture = CaptureService::new(&ws.0);
        let single = capture.add("灵光一现的短想法", "app").unwrap().unwrap();
        let multi = capture
            .add("阅读摘录\n第一段思考\n第二段总结", "app")
            .unwrap()
            .unwrap();

        let date = NaiveDate::from_ymd_opt(2026, 11, 15).unwrap();
        let journal_path = archive_to_journal(&capture, &ws.0, &single.id, date).unwrap();
        assert!(
            journal_path.ends_with("日记/2026-11-15.md")
                || journal_path.ends_with("日记\\2026-11-15.md")
        );
        assert!(journal_path.is_file());

        let journal_path_2 = archive_to_journal(&capture, &ws.0, &multi.id, date).unwrap();
        assert_eq!(journal_path, journal_path_2);

        let text = std::fs::read_to_string(&journal_path).unwrap();
        assert!(text.contains("灵光一现的短想法"), "journal text:\n{text}");
        assert!(text.contains("阅读摘录"), "journal text:\n{text}");
        assert!(
            text.contains("第一段思考\n第二段总结"),
            "journal text:\n{text}"
        );

        let archived = capture.list_items("archived");
        assert_eq!(archived.len(), 2);
        assert!(archived.iter().all(|i| {
            i.archived_path.as_deref() == Some(journal_path.to_string_lossy().as_ref())
        }));
    }

    #[test]
    fn archive_to_base_appends_valid_row_round_trips_and_marks_archived() {
        let ws = TempWorkspace::new("base");
        let capture = CaptureService::new(&ws.0);
        let item = capture
            .add("Rust 异步运行时对比\nTokio vs smol 笔记", "app")
            .unwrap()
            .unwrap();

        let mut table = base::create_base_table("阅读清单");
        table
            .fields
            .push(base::create_base_field(FieldType::Text, "正文"));
        table
            .fields
            .push(base::create_base_field(FieldType::Date, "日期"));
        let doc = BaseDocument {
            format: "mochi-base".into(),
            version: base::BASE_DOCUMENT_VERSION as u32,
            active_table_id: Some(table.id.clone()),
            tables: vec![table],
            extra: Map::new(),
        };
        let mcb_path = ws.0.join("阅读清单.mcb");
        std::fs::write(&mcb_path, base::serialize_base_document(&doc).unwrap()).unwrap();

        let record_id = archive_to_base(&capture, &item.id, &mcb_path).unwrap();
        let reloaded =
            base::parse_base_document(&std::fs::read_to_string(&mcb_path).unwrap()).unwrap();
        assert_eq!(reloaded.tables[0].records.len(), 1);
        let rec = &reloaded.tables[0].records[0];
        assert_eq!(rec.id, record_id);
        let title_fid = &reloaded.tables[0].fields[0].id;
        let body_fid = &reloaded.tables[0].fields[1].id;
        let date_fid = &reloaded.tables[0].fields[2].id;
        assert_eq!(
            rec.values[title_fid],
            Value::String("Rust 异步运行时对比".into())
        );
        assert_eq!(
            rec.values[body_fid],
            Value::String("Rust 异步运行时对比\nTokio vs smol 笔记".into())
        );
        assert!(rec.values[date_fid].as_str().is_some_and(|d| d.len() == 10));

        let updated = capture
            .list_items("all")
            .into_iter()
            .find(|i| i.id == item.id)
            .unwrap();
        assert_eq!(updated.status, "archived");
        assert_eq!(
            updated.archived_path.as_deref(),
            Some(mcb_path.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn convert_to_task_on_date_sets_planned_for_and_archives_item() {
        let ws = TempWorkspace::new("task-date");
        let capture = CaptureService::new(&ws.0);
        let agenda = AgendaStore::new(&ws.0);
        let item = capture
            .add("周五下午提交里程碑报告\n附上测试覆盖率截图", "app")
            .unwrap()
            .unwrap();

        let task = capture
            .convert_to_task_on_date(
                &item.id,
                &agenda,
                Some("2026-11-20"),
                Some("提交里程碑报告"),
            )
            .unwrap();
        assert_eq!(task.title, "提交里程碑报告");
        assert_eq!(task.planned_for.as_deref(), Some("2026-11-20"));
        assert_eq!(task.due.as_deref(), Some("2026-11-20"));
        assert_eq!(task.source, "收件箱");

        let updated = capture
            .list_items("all")
            .into_iter()
            .find(|i| i.id == item.id)
            .unwrap();
        assert_eq!(updated.status, "archived");
    }

    #[test]
    fn parse_and_validate_triage_handles_fenced_json_fallbacks_and_path_traversal() {
        let ws = TempWorkspace::new("parse");
        let capture = CaptureService::new(&ws.0);
        let a = capture.add("学习 Rust 宏展开", "app").unwrap().unwrap();
        let b = capture.add("下周三买火车票", "app").unwrap().unwrap();
        let c = capture
            .add("好书推荐：《设计数据密集型应用》", "app")
            .unwrap()
            .unwrap();
        let d = capture.add("今天心情很不错", "app").unwrap().unwrap();
        let items = vec![a.clone(), b.clone(), c.clone(), d.clone()];

        let folders = vec!["知识库/编程".to_string(), "知识库/阅读".to_string()];
        let bases = vec!["知识库/书单.mcb".to_string()];
        let today = NaiveDate::from_ymd_opt(2026, 11, 15).unwrap();

        let fenced = format!(
            "下面是分拣结果：\n```json\n[\n\
              {{\"itemId\": \"{}\", \"action\": \"archive_folder\", \"targetPath\": \"知识库/不存在的子目录\", \"reason\": \"技术笔记\"}},\n\
              {{\"itemId\": \"{}\", \"action\": \"schedule_task\", \"targetDate\": \"invalid-date\", \"taskTitle\": \"买火车票\", \"reason\": \"出行待办\"}},\n\
              {{\"itemId\": \"{}\", \"action\": \"append_base\", \"targetPath\": \"知识库\\\\书单.MCB\", \"reason\": \"加入书单\"}},\n\
              {{\"itemId\": \"{}\", \"action\": \"append_journal\", \"reason\": \"日常记录\"}}\n\
            ]\n```",
            a.id, b.id, c.id, d.id
        );

        let suggestions =
            parse_and_validate_triage(&fenced, &items, &folders, &bases, today).unwrap();
        assert_eq!(suggestions.len(), 4);
        assert_eq!(
            suggestions[0].target,
            TriageTarget::ArchiveFolder {
                rel_path: "知识库/编程".into()
            }
        );
        assert_eq!(
            suggestions[1].target,
            TriageTarget::ScheduleTask {
                date: "2026-11-15".into(),
                title: "买火车票".into()
            }
        );
        assert_eq!(
            suggestions[2].target,
            TriageTarget::AppendBase {
                rel_path: "知识库/书单.mcb".into()
            }
        );
        assert_eq!(suggestions[3].target, TriageTarget::AppendJournal);

        // Path traversal must be rejected.
        let traversal = format!(
            "[{{\"itemId\": \"{}\", \"action\": \"archive_folder\", \"targetPath\": \"../secret\", \"reason\": \"bad\"}}]",
            a.id
        );
        assert!(
            parse_and_validate_triage(&traversal, &items, &folders, &bases, today)
                .unwrap()
                .is_empty()
        );
    }
}
