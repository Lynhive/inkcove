//! AI 日程报告的数据采集与渲染。
//! 快照仅记录采集时刻的客观状态，不反向推演历史变更过程。
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{documents::AgendaDocumentService, time, AgendaData, AgendaStore, LogEntry};
use crate::analytics::{ActivityEvent, ActivityEventType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportPeriod {
    Day,
    Week,
    Month,
}

impl ReportPeriod {
    pub fn folder(self) -> &'static str {
        match self {
            Self::Day => "日报",
            Self::Week => "周报",
            Self::Month => "月报",
        }
    }
    pub fn label(self) -> &'static str {
        mochi_i18n::text(match self {
            Self::Day => "agenda.report.day",
            Self::Week => "agenda.report.week",
            Self::Month => "agenda.report.month",
        })
    }
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "day" | "日报" => Some(Self::Day),
            "week" | "周报" => Some(Self::Week),
            "month" | "月报" => Some(Self::Month),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportRange {
    pub period: ReportPeriod,
    pub start: NaiveDate,
    pub end: NaiveDate,
}
impl ReportRange {
    pub fn for_period(period: ReportPeriod, date: NaiveDate) -> Self {
        let start = match period {
            ReportPeriod::Day => date,
            ReportPeriod::Week => {
                date - chrono::Duration::days(date.weekday().num_days_from_monday() as i64)
            }
            ReportPeriod::Month => NaiveDate::from_ymd_opt(date.year(), date.month(), 1).unwrap(),
        };
        let end = match period {
            ReportPeriod::Day => start,
            ReportPeriod::Week => start + chrono::Duration::days(6),
            ReportPeriod::Month => {
                let next = if start.month() == 12 {
                    NaiveDate::from_ymd_opt(start.year() + 1, 1, 1)
                } else {
                    NaiveDate::from_ymd_opt(start.year(), start.month() + 1, 1)
                }
                .unwrap();
                next - chrono::Duration::days(1)
            }
        };
        Self { period, start, end }
    }
    pub fn contains(&self, date: NaiveDate) -> bool {
        date >= self.start && date <= self.end
    }
    pub fn contains_stamp(&self, stamp: &str) -> bool {
        crate::jstime::try_parse(stamp)
            .map(|date| self.contains(date.with_timezone(&Local).date_naive()))
            .or_else(|| time::parse_stamp(stamp).map(|date| self.contains(date.date())))
            .or_else(|| time::parse_date(stamp).map(|date| self.contains(date)))
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WrittenDocument {
    pub path: String,
    pub title: String,
    pub url: String,
    pub created: usize,
    pub saved: usize,
    pub words_delta: i64,
    pub first_at: String,
    pub last_at: String,
    pub exists: bool,
    pub excerpt: Option<String>,
    pub excerpt_truncated: bool,
    pub linked_items: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportContext {
    pub range: ReportRange,
    pub collected_at: String,
    pub activity_events: Vec<ActivityEvent>,
    pub written_documents: Vec<WrittenDocument>,
    pub agenda: Value,
    pub statistics: BTreeMap<String, usize>,
    pub changes: Vec<LogEntry>,
    pub limitations: Vec<String>,
}

/// All recorded events in the inclusive local calendar-date range, no top-N cap.
pub fn activity_range(
    workspace: &Path,
    start: NaiveDate,
    end: NaiveDate,
    now: NaiveDateTime,
) -> Result<Vec<ActivityEvent>> {
    if end < start {
        bail!(mochi_i18n::text("agenda.report.error.range_order"));
    }
    // The analytics reader deliberately supports at most 24 monthly files.
    // Reject a wider range instead of silently pretending it is complete.
    let months = (end.year() - start.year()) * 12 + end.month() as i32 - start.month() as i32;
    if months >= 24 {
        bail!(mochi_i18n::text("agenda.report.error.range_limit"));
    }
    let start_local = Local
        .from_local_datetime(&start.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .context(mochi_i18n::text("agenda.report.error.local_start"))?;
    let end_wall = end
        .and_hms_opt(23, 59, 59)
        .unwrap()
        .and_utc()
        .timestamp_millis()
        + 999;
    let end_wall = chrono::DateTime::from_timestamp_millis(end_wall)
        .unwrap()
        .naive_utc()
        .min(now);
    if end_wall < start_local.naive_local() {
        return Ok(vec![]);
    }
    let end_local = Local
        .from_local_datetime(&end_wall)
        .latest()
        .context(mochi_i18n::text("agenda.report.error.local_end"))?;
    Ok(crate::analytics::read_events(
        workspace,
        start_local,
        end_local,
    ))
}

fn safe_activity_path(workspace: &Path, relative: &str) -> Option<PathBuf> {
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let absolute = workspace.join(path);
    // Existing links must not cause a source excerpt to read outside the workspace.
    if absolute.exists()
        && !absolute
            .canonicalize()
            .ok()?
            .starts_with(workspace.canonicalize().ok()?)
    {
        return None;
    }
    Some(absolute)
}

pub fn written_documents(workspace: &Path, events: &[ActivityEvent]) -> Vec<WrittenDocument> {
    let mut docs: BTreeMap<String, WrittenDocument> = BTreeMap::new();
    for event in events.iter().filter(|e| {
        matches!(
            e.kind,
            ActivityEventType::FileCreate | ActivityEventType::FileSave
        )
    }) {
        let Some(relative) = event.relative_path.as_deref() else {
            continue;
        };
        let Some(path) = safe_activity_path(workspace, relative) else {
            continue;
        };
        let doc = docs
            .entry(relative.to_owned())
            .or_insert_with(|| WrittenDocument {
                path: relative.to_owned(),
                title: path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                url: crate::mochi_url::build_mochi_resource_url(
                    &path,
                    crate::mochi_url::ResourceKind::File,
                    Some(workspace),
                ),
                first_at: event.timestamp.clone(),
                ..Default::default()
            });
        match event.kind {
            ActivityEventType::FileCreate => doc.created += 1,
            ActivityEventType::FileSave => doc.saved += 1,
            _ => {}
        }
        doc.words_delta += event.words_delta_or_zero();
        doc.last_at = event.timestamp.clone();
        doc.exists = path.is_file();
    }
    docs.into_values().collect()
}

fn record_in_range(record: &Value, range: &ReportRange) -> bool {
    [
        "created_at",
        "updated_at",
        "completed_at",
        "closed_at",
        "confirmed_at",
        "start",
        "due",
        "planned_for",
        "occurrence",
    ]
    .iter()
    .any(|key| {
        record
            .get(*key)
            .and_then(Value::as_str)
            .is_some_and(|stamp| range.contains_stamp(stamp))
    })
}

fn task_period_related(
    task: &super::Task,
    range: &ReportRange,
    scheduled: &BTreeSet<String>,
) -> bool {
    if scheduled.contains(&task.id) {
        return true;
    }
    if task.routine_id.is_some() && task.occurrence.is_some() {
        // Cache/materialization timestamps are not evidence that a future
        // occurrence was created, changed or handled by the user in this period.
        return [
            &task.occurrence,
            &task.start,
            &task.due,
            &task.planned_for,
            &task.completed_at,
        ]
        .into_iter()
        .flatten()
        .any(|stamp| range.contains_stamp(stamp));
    }
    serde_json::to_value(task).is_ok_and(|record| record_in_range(&record, range))
}

fn history_in_range(
    store: &AgendaStore,
    range: &ReportRange,
) -> (Vec<LogEntry>, usize, Option<String>) {
    // Read the surviving file directly: UI history(200) is intentionally not the report API.
    let path = store.dir().join("log.jsonl");
    let (source, error) = match std::fs::read_to_string(&path) {
        Ok(source) => (source, None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (String::new(), None),
        Err(error) => (
            String::new(),
            Some(mochi_i18n::message(
                "agenda.report.limit.history_error",
                &[("error", error.to_string())],
            )),
        ),
    };
    let mut malformed = 0;
    let changes = source
        .lines()
        .filter_map(|line| {
            if line.trim().is_empty() {
                return None;
            }
            match serde_json::from_str::<LogEntry>(line) {
                Ok(entry) if range.contains_stamp(&entry.at) => Some(entry),
                Ok(_) => None,
                Err(_) => {
                    malformed += 1;
                    None
                }
            }
        })
        .collect();
    (changes, malformed, error)
}

pub fn collect_context(
    workspace: &Path,
    range: ReportRange,
    now: NaiveDateTime,
) -> Result<ReportContext> {
    collect_context_visible(workspace, range, now, |_| true)
}

pub fn collect_context_visible(
    workspace: &Path,
    range: ReportRange,
    now: NaiveDateTime,
    visible: impl Fn(&Path) -> bool,
) -> Result<ReportContext> {
    let store = AgendaStore::new(workspace);
    let data = store.load()?;
    context_from_data(workspace, range, now, &data, &store, &visible)
}

fn context_from_data(
    workspace: &Path,
    range: ReportRange,
    now: NaiveDateTime,
    data: &AgendaData,
    store: &AgendaStore,
    visible: &impl Fn(&Path) -> bool,
) -> Result<ReportContext> {
    let mut events = activity_range(workspace, range.start, range.end, now)?;
    let original_count = events.len();
    events.retain(|event| {
        event
            .relative_path
            .as_deref()
            .is_none_or(|relative| visible(&workspace.join(relative)))
    });
    let mut docs = written_documents(workspace, &events);
    let service = AgendaDocumentService::new(workspace);
    let (mounts, link_error) = match service.all_mounts_for_data(data) {
        Ok(mounts) => (
            mounts
                .into_iter()
                .filter(|mount| visible(&workspace.join(&mount.document_path)))
                .collect::<Vec<_>>(),
            None,
        ),
        Err(error) => (
            vec![],
            Some(mochi_i18n::message(
                "agenda.report.limit.link_error",
                &[("error", format!("{error:#}"))],
            )),
        ),
    };
    let item_mounts = |id: &str| {
        mounts
            .iter()
            .filter(|mount| mount.item_id == id)
            .collect::<Vec<_>>()
    };
    for doc in &mut docs {
        let path = workspace.join(&doc.path);
        doc.linked_items = mounts
            .iter()
            .filter(|mount| {
                if cfg!(windows) {
                    mount.document_path.eq_ignore_ascii_case(&doc.path)
                } else {
                    mount.document_path == doc.path
                }
            })
            .filter_map(|mount| serde_json::to_value(mount).ok())
            .collect();
        // Excerpts are present-day saved sources, not a claim about period-end contents.
        if matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(|extension| extension.to_ascii_lowercase())
                .as_deref(),
            Some("mc" | "md" | "txt")
        ) {
            if let Ok(file) = std::fs::File::open(&path) {
                let full_size = file.metadata().ok().map(|metadata| metadata.len());
                let mut bytes = vec![];
                if file.take(16_001).read_to_end(&mut bytes).is_ok() {
                    let source = String::from_utf8_lossy(&bytes);
                    doc.excerpt_truncated = source.chars().count() > 4000
                        || full_size.is_some_and(|size| size > bytes.len() as u64);
                    doc.excerpt = Some(crate::text_util::truncate_chars(&source, 4000).to_owned());
                }
            }
        }
    }
    let entries: Vec<Value> = data
        .entries
        .iter()
        .filter(|e| {
            time::parse_stamp(&e.start)
                .zip(time::parse_stamp(&e.end))
                .is_some_and(|(start, end)| start.date() <= range.end && end.date() >= range.start)
        })
        .map(|entry| {
            let mut value = serde_json::to_value(entry).unwrap_or_default();
            value["displayTitle"] = json!(data.entry_title(entry));
            value
        })
        .collect();
    let scheduled: BTreeSet<String> = entries
        .iter()
        .filter_map(|e| e["task_id"].as_str().map(str::to_owned))
        .collect();
    let tasks: Vec<Value> = data
        .tasks
        .iter()
        .filter(|t| !t.recurrence_template)
        .filter_map(|task| {
            let mut record = serde_json::to_value(task).ok()?;
            let period_related = task_period_related(task, &range, &scheduled);
            let actionable = task.deleted_at.is_none()
                && task.archived_at.is_none()
                && task.status.is_open()
                && super::query::has_started(task, now);
            if !period_related && !actionable {
                return None;
            }
            record["periodRelated"] = json!(period_related);
            record["currentlyActionable"] = json!(actionable);
            record["scheduledInPeriod"] = json!(scheduled.contains(&task.id));
            record["documents"] = json!(item_mounts(&task.id));
            Some(record)
        })
        .collect();
    let enriched = |records: Vec<Value>| {
        records
            .into_iter()
            .map(|mut value| {
                if let Some(id) = value["id"].as_str() {
                    value["documents"] = json!(item_mounts(id));
                }
                value["changedInPeriod"] = json!(record_in_range(&value, &range));
                value
            })
            .collect::<Vec<_>>()
    };
    let mut statistics = BTreeMap::new();
    statistics.insert("writtenDocuments".into(), docs.len());
    statistics.insert(
        "createdDocuments".into(),
        docs.iter().filter(|d| d.created > 0).count(),
    );
    statistics.insert("saveEvents".into(), docs.iter().map(|d| d.saved).sum());
    for (name, status) in [
        ("completedTasks", "done"),
        ("failedTasks", "failed"),
        ("cancelledTasks", "cancelled"),
    ] {
        statistics.insert(
            name.into(),
            tasks
                .iter()
                .filter(|t| t["periodRelated"] == true && t["status"] == status)
                .count(),
        );
    }
    statistics.insert(
        "openTasks".into(),
        tasks
            .iter()
            .filter(|t| t["currentlyActionable"] == true)
            .count(),
    );
    statistics.insert(
        "unprocessedSchedules".into(),
        entries
            .iter()
            .filter(|e| {
                e["schedule_type"] != "daily_life"
                    && e["status"] == "planned"
                    && e["start"]
                        .as_str()
                        .and_then(time::parse_stamp)
                        .is_some_and(|start| start <= now)
            })
            .count(),
    );
    statistics.insert("scheduledItems".into(), entries.len());
    let (changes, malformed, history_error) = history_in_range(store, &range);
    statistics.insert("recordedChangeBatches".into(), changes.len());
    let mut limitations = ["activity", "snapshot", "history", "excerpts", "completion"]
        .iter()
        .map(|key| mochi_i18n::text(&format!("agenda.report.limit.{key}")).to_string())
        .collect::<Vec<_>>();
    if range.end >= now.date() {
        limitations.push(mochi_i18n::message(
            "agenda.report.limit.ongoing",
            &[("time", now.format("%Y-%m-%d %H:%M").to_string())],
        ));
    }
    if malformed > 0 {
        limitations.push(mochi_i18n::message(
            "agenda.report.limit.malformed",
            &[("count", malformed.to_string())],
        ));
    }
    if let Some(error) = link_error {
        limitations.push(error);
    }
    if let Some(error) = history_error {
        limitations.push(error);
    }
    if original_count != events.len() {
        limitations.push(mochi_i18n::message(
            "agenda.report.limit.hidden",
            &[("count", (original_count - events.len()).to_string())],
        ));
    }
    let agenda = json!({
        "tasks": tasks, "entries": entries,
        "projects": enriched(data.projects.iter().filter_map(|r|serde_json::to_value(r).ok()).collect()),
        "wishes": enriched(data.wishes.iter().filter_map(|r|serde_json::to_value(r).ok()).collect()),
        "goals": enriched(data.goals.iter().filter_map(|r|serde_json::to_value(r).ok()).collect()),
        "routines": data.routines, "occurrenceBacklog": data.occurrence_backlog,
    });
    Ok(ReportContext {
        range,
        collected_at: now.format("%Y-%m-%dT%H:%M:%S").to_string(),
        activity_events: events,
        written_documents: docs,
        agenda,
        statistics,
        changes,
        limitations,
    })
}

/// The model authors every analytical section; deterministic facts are added separately.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthoredReport {
    pub summary: String,
    pub progress: String,
    pub risks: String,
    pub reflection: String,
}
impl AuthoredReport {
    pub fn parse(source: &str) -> Result<Self> {
        let source = source.trim();
        let source = source
            .strip_prefix("```json")
            .or_else(|| source.strip_prefix("```"))
            .map(|s| s.trim().strip_suffix("```").unwrap_or(s).trim())
            .unwrap_or(source);
        let authored: Self = serde_json::from_str(source)
            .context(mochi_i18n::text("agenda.report.error.invalid_content"))?;
        if [
            &authored.summary,
            &authored.progress,
            &authored.risks,
            &authored.reflection,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
        {
            bail!(mochi_i18n::text("agenda.report.error.incomplete_content"));
        }
        Ok(authored)
    }
}

fn cell(value: &str) -> String {
    value
        .replace('|', "\\|")
        .replace(['\n', '\r'], " ")
        .replace('[', "\\[")
        .replace(']', "\\]")
}
pub fn render_report(context: &ReportContext, authored: &AuthoredReport) -> String {
    let text = mochi_i18n::text;
    let banner = mochi_i18n::message(
        "agenda.report.render.banner",
        &[("time", context.collected_at.clone())],
    );
    let mut out = format!(
        "# {} · {}{}\n\n> {}\n\n## {}\n\n{}\n\n## {}\n\n| {} | {} |\n| --- | ---: |\n",
        context.range.period.label(),
        context.range.start,
        if context.range.start == context.range.end {
            String::new()
        } else {
            format!(" — {}", context.range.end)
        },
        banner,
        text("agenda.report.render.summary"),
        authored.summary.trim(),
        text("agenda.report.render.statistics"),
        text("agenda.report.render.metric"),
        text("agenda.report.render.count")
    );
    for name in [
        "writtenDocuments",
        "createdDocuments",
        "saveEvents",
        "completedTasks",
        "failedTasks",
        "openTasks",
        "unprocessedSchedules",
        "scheduledItems",
        "recordedChangeBatches",
    ] {
        let label = text(&format!("agenda.report.stat.{name}"));
        out.push_str(&format!(
            "| {label} | {} |\n",
            context.statistics.get(name).copied().unwrap_or(0)
        ));
    }
    out.push_str(&format!("\n## {}\n\n{}\n\n## {}\n\n{}\n\n## {}\n\n{}\n\n## {}\n\n| {} | {} | {} | {} |\n| --- | ---: | ---: | --- |\n", text("agenda.report.render.progress"),authored.progress.trim(),text("agenda.report.render.risks"),authored.risks.trim(),text("agenda.report.render.reflection"),authored.reflection.trim(),text("agenda.report.render.documents"),text("agenda.report.render.document"),text("agenda.report.render.created"),text("agenda.report.render.saved"),text("agenda.report.render.linked_items")));
    for doc in &context.written_documents {
        let linked = doc
            .linked_items
            .iter()
            .filter_map(|v| v["itemId"].as_str().or_else(|| v["item_id"].as_str()))
            .collect::<Vec<_>>()
            .join("、");
        out.push_str(&format!(
            "| [{}]({}){} | {} | {} | {} |\n",
            cell(&doc.title),
            doc.url,
            if doc.exists {
                ""
            } else {
                text("agenda.report.render.missing_document")
            },
            doc.created,
            doc.saved,
            cell(&linked)
        ));
    }
    if context.written_documents.is_empty() {
        out.push_str(&format!(
            "| {} | 0 | 0 | — |\n",
            text("agenda.report.render.no_documents")
        ));
    }
    out.push_str(&format!(
        "\n## {}\n\n",
        text("agenda.report.render.boundaries")
    ));
    for limitation in &context.limitations {
        out.push_str(&format!("- {limitation}\n"));
    }
    out.push_str(&format!(
        "\n<details>\n<summary>{}</summary>\n\n| {} | {} | {} | {} |\n| --- | --- | --- | --- |\n",
        text("agenda.report.render.detail_items"),
        text("agenda.report.render.kind"),
        text("agenda.report.render.title"),
        text("agenda.report.render.status"),
        text("agenda.report.render.date")
    ));
    for (key, kind) in [
        ("tasks", super::Kind::Task),
        ("entries", super::Kind::Entry),
        ("projects", super::Kind::Project),
        ("goals", super::Kind::Goal),
        ("wishes", super::Kind::Wish),
    ] {
        for record in context.agenda[key].as_array().into_iter().flatten() {
            let title = record["displayTitle"]
                .as_str()
                .or_else(|| record["title"].as_str())
                .or_else(|| record["name"].as_str())
                .unwrap_or("—");
            let status = record["status"].as_str().unwrap_or("—");
            let status = match kind {
                super::Kind::Task => {
                    super::TaskStatus::from_wire(status).map(|status| status.label())
                }
                super::Kind::Entry => {
                    super::EntryStatus::from_wire(status).map(|status| status.label())
                }
                super::Kind::Project => {
                    super::ProjectStatus::from_wire(status).map(|status| status.label())
                }
                super::Kind::Goal => {
                    super::GoalStatus::from_wire(status).map(|status| status.label())
                }
                super::Kind::Wish => {
                    super::WishStatus::from_wire(status).map(|status| status.label())
                }
                _ => None,
            }
            .unwrap_or(status);
            let date = record["start"]
                .as_str()
                .or_else(|| record["due"].as_str())
                .or_else(|| record["target_date"].as_str())
                .unwrap_or("—");
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                kind.label(),
                cell(title),
                cell(status),
                cell(date)
            ));
        }
    }
    out.push_str(&format!(
        "\n</details>\n\n<details>\n<summary>{}</summary>\n\n",
        text("agenda.report.render.detail_changes")
    ));
    for change in &context.changes {
        out.push_str(&format!(
            "- **{}**（{}）：{}\n",
            change.at,
            change.source.label(),
            change
                .lines
                .iter()
                .map(|s| cell(s))
                .collect::<Vec<_>>()
                .join("；")
        ));
    }
    if context.changes.is_empty() {
        out.push_str(text("agenda.report.render.no_changes"));
        out.push('\n');
    }
    out.push_str("\n</details>\n");
    if let Ok(facts) = serde_json::to_string_pretty(context) {
        out.push_str(&format!(
            "\n<details>\n<summary>{}</summary>\n\n```json\n{}\n```\n\n</details>\n",
            text("agenda.report.render.full_facts"),
            facts
        ));
    }
    out
}

/// Never overwrites an existing report; regeneration creates a new version.
pub fn save_report(
    workspace: &Path,
    context: &ReportContext,
    authored: &AuthoredReport,
) -> Result<PathBuf> {
    let path = AgendaDocumentService::new(workspace).create_document(
        context.range.period.folder(),
        context.range.period.folder(),
        context.range.start,
        &render_report(context, authored),
    )?;
    crate::analytics::record_input(
        workspace,
        &crate::analytics::ActivityInput {
            kind: Some(ActivityEventType::FileCreate),
            path: Some(path.to_string_lossy().into_owned()),
            ..Default::default()
        },
    );
    Ok(path)
}

pub fn existing_report(workspace: &Path, range: &ReportRange) -> Result<Option<PathBuf>> {
    let Some(library) = AgendaDocumentService::new(workspace).library_path()? else {
        return Ok(None);
    };
    let folder = library.join(range.period.folder());
    if !folder.is_dir() {
        return Ok(None);
    }
    let prefix = format!("{}{}", range.period.folder(), range.start);
    let mut reports: Vec<_> = std::fs::read_dir(folder)?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let stem = path.file_stem()?.to_str()?;
            // Accept the service's optional separator and numbered conflict suffix only.
            let compact = stem.replace([' ', '·'], "");
            let suffix = compact.strip_prefix(&prefix)?;
            let valid_suffix = suffix.is_empty()
                || (suffix.starts_with('（') && suffix.ends_with('）'))
                || (suffix.starts_with('(') && suffix.ends_with(')'));
            if !valid_suffix {
                return None;
            }
            if path.extension()?.to_str()? != "mc" || !path.is_file() {
                return None;
            }
            Some((entry.metadata().ok()?.modified().ok()?, path))
        })
        .collect();
    reports.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(reports.pop().map(|(_, path)| path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_ranges_include_leap_day_and_use_monday() {
        let date = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        assert_eq!(ReportRange::for_period(ReportPeriod::Month, date).end, date);
        assert_eq!(
            ReportRange::for_period(ReportPeriod::Week, date).start,
            NaiveDate::from_ymd_opt(2024, 2, 26).unwrap()
        );
    }
    #[test]
    fn materializing_future_occurrences_does_not_make_them_today_activity() {
        let day = NaiveDate::from_ymd_opt(2026, 10, 8).unwrap();
        let range = ReportRange::for_period(ReportPeriod::Day, day);
        let tasks = (0..43)
            .map(|offset| {
                let occurrence = (day + chrono::Duration::days(offset)).to_string();
                super::super::Task {
                    id: format!("task-occ-routine-1-{occurrence}"),
                    routine_id: Some("routine-1".into()),
                    occurrence: Some(occurrence.clone()),
                    start: Some(occurrence),
                    created_at: "2026-10-08T00:00:00Z".into(),
                    updated_at: "2026-10-08T00:00:00Z".into(),
                    ..Default::default()
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            tasks
                .iter()
                .filter(|task| task_period_related(task, &range, &BTreeSet::new()))
                .count(),
            1
        );
        assert_eq!(
            tasks
                .iter()
                .filter(|task| super::super::query::is_actionable_task(
                    task,
                    day.and_hms_opt(12, 0, 0).unwrap()
                ))
                .count(),
            1
        );
    }
    #[test]
    fn open_is_never_a_written_document() {
        let event: ActivityEvent = serde_json::from_value(json!({"version":1,"id":"x","type":"file_open","timestamp":"2026-10-08T00:00:00Z","relativePath":"notes/a.mc"})).unwrap();
        assert!(written_documents(Path::new("unused"), &[event]).is_empty());
    }
    #[test]
    fn writing_is_complete_and_deduplicated_with_save_counts() {
        let events = ["file_create","file_save","file_open","file_save"].iter().map(|kind|
            serde_json::from_value(json!({"version":1,"id":kind,"type":kind,"timestamp":"2026-10-08T00:00:00Z","relativePath":"notes/a.mc","wordsDelta":2})).unwrap()
        ).collect::<Vec<_>>();
        let docs = written_documents(Path::new("unused"), &events);
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].created, 1);
        assert_eq!(docs[0].saved, 2);
        assert_eq!(docs[0].words_delta, 6);
    }
    #[test]
    fn rendered_report_keeps_model_analysis_and_collapsible_evidence() {
        let context = ReportContext {
            range: ReportRange::for_period(
                ReportPeriod::Day,
                NaiveDate::from_ymd_opt(2026, 10, 8).unwrap(),
            ),
            collected_at: "2026-10-08T12:00:00".into(),
            activity_events: vec![],
            written_documents: vec![],
            agenda: json!({"tasks":[{"title":"未能完成的事项","status":"failed"}]}),
            statistics: BTreeMap::new(),
            changes: vec![],
            limitations: vec!["日志可能裁剪".into()],
        };
        let authored = AuthoredReport {
            summary: "来自模型的摘要".into(),
            progress: "来自模型的进展".into(),
            risks: "来自模型的风险".into(),
            reflection: "来自模型的复盘".into(),
        };
        let rendered = render_report(&context, &authored);
        assert!(rendered.contains(&authored.summary));
        assert!(rendered.contains("<details>"));
        assert!(rendered.contains("未能完成的事项"));
        assert!(rendered.contains("日志可能裁剪"));
        assert!(!rendered.contains("明日计划"));
        mochi_i18n::with_locale("en", || {
            let rendered = render_report(&context, &authored);
            assert!(rendered.contains("## Summary"));
            assert!(rendered.contains("| Metric | Count |"));
            assert!(rendered.contains("<summary>Detailed items and schedules</summary>"));
            assert!(!rendered.contains("## 摘要"));
        });
    }
    #[test]
    fn invalid_or_incomplete_ai_content_is_not_a_report() {
        assert!(AuthoredReport::parse("我无法生成报告").is_err());
        assert!(AuthoredReport::parse(
            r#"{"summary":"","progress":"x","risks":"x","reflection":"x"}"#
        )
        .is_err());
        assert!(AuthoredReport::parse("```json\n{\"summary\":\"真实摘要\",\"progress\":\"x\",\"risks\":\"x\",\"reflection\":\"x\"}\n```").is_ok());
    }
}
