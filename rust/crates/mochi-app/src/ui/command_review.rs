//! 命令审批只读预览；完整命令和工作目录可滚动查看，不允许编辑后执行旧内容。
use super::{
    draw::{DrawList, TextStyle},
    layout::Rect,
    theme::Palette,
    widgets::{FieldLook, TextField},
};
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Copy,
    Cancel,
    Reject,
    Execute,
}

/// 审批界面由 shell 命令、文件提案和原生导出队列共用。须显式区分类型，
/// 以便应用层将审批结果准确派发给各自的处理流程。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewKind {
    ShellCommand,
    Script,
    FileChange,
    DocumentExport,
}

pub struct State {
    pub request: crate::export_requests::Request,
    pub field: TextField,
    pub error: String,
    /// Whether the error describes a persisted-content conflict rather than
    /// an operation failure. Rendering must not infer this from localized text.
    pub conflict: bool,
    pub review_kind: ReviewKind,
    pub file: Option<mochi_core::ai::agent_inbox::InboxEntry>,
    /// 本次预览涵盖的全部持久化收件箱条目。单条目预览继续用原有的
    /// `file` 字段以保持兼容；文档分组用这个向量整行批准或拒绝。
    pub files: Vec<mochi_core::ai::agent_inbox::InboxEntry>,
    pub base_text: Option<String>,
    pub base_disk: Option<Vec<u8>>,
    /// 分组文档写入的预检内容。只有当前缓冲区和磁盘内容仍与 `base_*`
    /// 一致时才会真正写入。
    pub proposed_text: Option<String>,
}
pub struct Layout {
    pub card: Rect,
    pub field: Rect,
    pub entries: Vec<(Rect, Hit)>,
}

fn large_title_extra() -> f32 {
    (TextStyle::Large.line_height() - 28.0).max(0.0)
}
impl State {
    pub fn can_force_overwrite(&self) -> bool {
        self.conflict
            && self.review_kind == ReviewKind::FileChange
            && self.files.len() <= 1
            && self.base_text.is_some()
            && self.file.as_ref().is_some_and(|file| {
                let value = file.to_value();
                file.kind() == "overwrite"
                    && file.content().is_some()
                    && value["operation"]["reason"] != "document-range"
                    && value["operation"].get("documentEdit").is_none()
            })
    }

    pub fn kind(&self) -> ReviewKind {
        self.review_kind
    }

    pub fn new(request: crate::export_requests::Request) -> Self {
        let mut field = TextField::new("");
        field.style = TextStyle::Mono;
        let data = request.shell_data();
        let is_script = data.get("script").is_some() || data["kind"] == "script";
        if is_script {
            field.set_text(&mochi_i18n::message(
                "ui.command_review.script_details",
                &[
                    (
                        "language",
                        data["script"]["language"]
                            .as_str()
                            .unwrap_or(mochi_i18n::text("ui.command_review.unknown"))
                            .to_owned(),
                    ),
                    (
                        "intent",
                        data["script"]["intent"]
                            .as_str()
                            .unwrap_or(mochi_i18n::text("ui.command_review.unknown"))
                            .to_owned(),
                    ),
                    ("summary", data["summary"].as_str().unwrap_or("").to_owned()),
                    ("working_directory", request.output.clone()),
                    (
                        "runtime",
                        data["runtime"]
                            .as_str()
                            .unwrap_or(mochi_i18n::text("ui.command_review.unavailable"))
                            .to_owned(),
                    ),
                    ("timeout", data["timeoutMs"].to_string()),
                    (
                        "input",
                        serde_json::to_string_pretty(&data["script"]["input"]).unwrap_or_default(),
                    ),
                    ("script", request.source.clone()),
                ],
            ));
        } else {
            field.set_text(&mochi_i18n::message(
                "ui.command_review.command_details",
                &[
                    ("working_directory", request.output.clone()),
                    ("command", request.source.clone()),
                ],
            ));
        }
        Self {
            request,
            field,
            error: String::new(),
            conflict: false,
            review_kind: if is_script {
                ReviewKind::Script
            } else {
                ReviewKind::ShellCommand
            },
            file: None,
            files: Vec::new(),
            base_text: None,
            base_disk: None,
            proposed_text: None,
        }
    }
    pub fn file(
        entry: mochi_core::ai::agent_inbox::InboxEntry,
        current: Option<String>,
        disk: Option<Vec<u8>>,
    ) -> Self {
        Self::files(vec![entry], current, disk)
    }

    /// 为排队中的原生文档导出构建只读预览。
    ///
    /// 导出请求带有源路径、输出格式、目标位置，以及入队时捕获的源内容
    /// （可选）。把这些字段一起展示，审批决策就有据可查，也能与 shell
    /// 命令预览区分开。
    pub fn document_export(request: crate::export_requests::Request) -> Self {
        let mut field = TextField::new("");
        field.style = TextStyle::Mono;
        let body = document_export_details(&request);
        field.set_text(&body);
        Self {
            request,
            field,
            error: String::new(),
            conflict: false,
            review_kind: ReviewKind::DocumentExport,
            file: None,
            files: Vec::new(),
            base_text: None,
            base_disk: None,
            proposed_text: None,
        }
    }

    /// 给偏爱 `new` 前缀构造函数命名的调用方一个语义化别名；两个构造
    /// 函数产生相同的导出预览状态。
    pub fn new_document_export(request: crate::export_requests::Request) -> Self {
        Self::document_export(request)
    }

    pub fn files(
        entries: Vec<mochi_core::ai::agent_inbox::InboxEntry>,
        current: Option<String>,
        disk: Option<Vec<u8>>,
    ) -> Self {
        let Some(entry) = entries.first() else {
            return Self::new(crate::export_requests::Request {
                id: String::new(),
                source: String::new(),
                output: String::new(),
                format: "file".into(),
                content: None,
                created_at: 0,
                state: "pending".into(),
                session_id: None,
            });
        };
        let body = if entries.len() > 1 {
            let details = entries
                .iter()
                .enumerate()
                .map(|(index, item)| approval_summary(index, item))
                .collect::<Vec<_>>()
                .join("\n\n");
            mochi_i18n::message(
                "ui.command_review.grouped_changes",
                &[
                    ("path", entry.path().to_owned()),
                    ("count", entries.len().to_string()),
                    ("details", details),
                ],
            )
        } else if entry.kind() == "block-edit" {
            let value = entry.to_value();
            let edit = &value["operation"]["blockEdit"];
            let before = edit["oldText"]
                .as_str()
                .unwrap_or(mochi_i18n::text("ui.command_review.missing_original"));
            let after = edit["newText"]
                .as_str()
                .unwrap_or(mochi_i18n::text("ui.command_review.missing_change"));
            let removed = before
                .lines()
                .map(|line| format!("- {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            let added = after
                .lines()
                .map(|line| format!("+ {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            mochi_i18n::message(
                "ui.command_review.block_change_details",
                &[
                    ("path", entry.path().to_owned()),
                    ("block", edit["blockId"].as_str().unwrap_or("?").to_owned()),
                    ("summary", edit["summary"].as_str().unwrap_or("").to_owned()),
                    ("removed", removed),
                    ("added", added),
                ],
            )
        } else if matches!(entry.kind(), "write" | "overwrite") {
            mochi_i18n::message(
                "ui.command_review.file_change_details",
                &[
                    ("path", entry.path().to_owned()),
                    (
                        "current",
                        current
                            .as_deref()
                            .unwrap_or(mochi_i18n::text(
                                "ui.command_review.file_missing_or_not_text",
                            ))
                            .to_owned(),
                    ),
                    (
                        "proposed",
                        entry
                            .content()
                            .unwrap_or(mochi_i18n::text("ui.command_review.content_not_provided"))
                            .to_owned(),
                    ),
                ],
            )
        } else {
            mochi_i18n::message(
                "ui.command_review.operation_details",
                &[
                    ("operation", entry.kind().to_owned()),
                    ("path", entry.path().to_owned()),
                    ("new_path", entry.new_path().unwrap_or("—").to_owned()),
                    (
                        "warning",
                        mochi_i18n::text(match entry.kind() {
                            "delete-folder" => "ui.command_review.delete_folder_warning",
                            "delete-file" => "ui.command_review.delete_file_warning",
                            _ => "ui.command_review.verify_path_warning",
                        })
                        .to_owned(),
                    ),
                ],
            )
        };
        let body = if entries.len() == 1 && entry.path().to_ascii_lowercase().ends_with(".mcb") {
            // Show the actual delta against the reviewed contents first; a large
            // JSON preimage should not bury the changes below hundreds of lines.
            let mut value = entry.to_value();
            if let Some(current) = current.as_deref() {
                value["operation"]["previousContent"] = current.into();
            }
            let summary = mochi_core::ai::agent_inbox::InboxEntry::from_value(&value)
                .and_then(|entry| base_change_summary(&entry));
            match summary.filter(|summary| !summary.is_empty()) {
                Some(summary) => format!(
                    "{}\n\n{}\n\n────────────────────────\n\n{}",
                    entry.path(),
                    summary,
                    body
                ),
                None => body,
            }
        } else {
            body
        };
        let proposed_source = if entries.len() > 1 {
            body.clone()
        } else if entry.kind() == "block-edit" {
            entry.to_value()["operation"]["blockEdit"]["newText"]
                .as_str()
                .unwrap_or(&body)
                .to_owned()
        } else {
            entry.content().unwrap_or(&body).to_owned()
        };
        let request = crate::export_requests::Request {
            id: entry.id().into(),
            source: proposed_source,
            output: entry.path().into(),
            format: "file".into(),
            content: None,
            created_at: 0,
            state: "pending".into(),
            session_id: None,
        };
        let mut s = Self::new(request);
        s.field.set_text(&body);
        s.base_text = current;
        s.base_disk = disk;
        s.review_kind = ReviewKind::FileChange;
        s.file = Some(entry.clone());
        s.files = entries;
        s
    }
}

fn document_export_details(request: &crate::export_requests::Request) -> String {
    let snapshot = match request.content.as_deref() {
        Some(content) => mochi_i18n::message(
            "ui.command_review.snapshot_present",
            &[
                ("count", content.chars().count().to_string()),
                (
                    "content",
                    if content.is_empty() {
                        mochi_i18n::text("ui.command_review.snapshot_empty")
                    } else {
                        content
                    }
                    .to_owned(),
                ),
            ],
        ),
        None => mochi_i18n::text("ui.command_review.snapshot_absent").to_owned(),
    };
    mochi_i18n::message(
        "ui.command_review.export_details",
        &[
            ("source", request.source.clone()),
            ("format", request.format.clone()),
            ("output", request.output.clone()),
            ("snapshot", snapshot),
        ],
    )
}

fn approval_summary(index: usize, entry: &mochi_core::ai::agent_inbox::InboxEntry) -> String {
    let heading = if entry.summary().is_empty() {
        entry.title()
    } else {
        entry.summary()
    };
    if entry.kind() == "block-edit" {
        let value = entry.to_value();
        let edit = &value["operation"]["blockEdit"];
        let before = edit["oldText"]
            .as_str()
            .unwrap_or(mochi_i18n::text("ui.command_review.missing_original"));
        let after = edit["newText"]
            .as_str()
            .unwrap_or(mochi_i18n::text("ui.command_review.missing_change"));
        return mochi_i18n::message(
            "ui.command_review.block_summary",
            &[
                ("index", (index + 1).to_string()),
                ("heading", heading.to_owned()),
                ("block", edit["blockId"].as_str().unwrap_or("?").to_owned()),
                ("before", before.replace('\n', "\n  - ")),
                ("after", after.replace('\n', "\n  + ")),
            ],
        );
    }
    if entry.path().to_ascii_lowercase().ends_with(".mcb")
        && matches!(entry.kind(), "write" | "overwrite")
    {
        if let Some(delta) = base_change_summary(entry) {
            return mochi_i18n::message(
                "ui.command_review.summary_with_details",
                &[
                    ("index", (index + 1).to_string()),
                    ("heading", heading.to_owned()),
                    ("details", delta),
                ],
            );
        }
    }
    mochi_i18n::message(
        "ui.command_review.summary",
        &[
            ("index", (index + 1).to_string()),
            ("heading", heading.to_owned()),
        ],
    )
}

fn base_change_summary(entry: &mochi_core::ai::agent_inbox::InboxEntry) -> Option<String> {
    let before = mochi_core::base::parse_base_document(entry.previous_content()?).ok()?;
    let after = mochi_core::base::parse_base_document(entry.content()?).ok()?;
    let mut lines = Vec::new();
    for table in &after.tables {
        let previous = before
            .tables
            .iter()
            .find(|candidate| candidate.id == table.id);
        let Some(previous) = previous else {
            lines.push(mochi_i18n::message(
                "ui.command_review.base_table_added",
                &[("table", table.name.clone())],
            ));
            continue;
        };
        for record in &table.records {
            match previous
                .records
                .iter()
                .find(|candidate| candidate.id == record.id)
            {
                None => {
                    let values = record
                        .values
                        .iter()
                        .map(|(field_id, value)| {
                            let name = base_field_name(previous, table, field_id);
                            format!("{}={}", name, compact_json(value))
                        })
                        .collect::<Vec<_>>()
                        .join("，");
                    lines.push(mochi_i18n::message(
                        "ui.command_review.base_record_added",
                        &[
                            ("table", table.name.clone()),
                            ("record", record.id.clone()),
                            ("values", values),
                        ],
                    ));
                }
                Some(old) if old != record => {
                    let changed = base_record_field_changes(previous, table, old, record);
                    let changed = if changed.is_empty() {
                        mochi_i18n::text("ui.command_review.base_record_metadata_updated")
                            .to_owned()
                    } else {
                        changed.join("，")
                    };
                    lines.push(mochi_i18n::message(
                        "ui.command_review.base_record_updated",
                        &[
                            ("table", table.name.clone()),
                            ("record", record.id.clone()),
                            ("changes", changed),
                        ],
                    ));
                }
                _ => {}
            }
        }
        for old_record in &previous.records {
            if !table
                .records
                .iter()
                .any(|record| record.id == old_record.id)
            {
                lines.push(mochi_i18n::message(
                    "ui.command_review.base_record_deleted",
                    &[
                        ("table", table.name.clone()),
                        ("record", old_record.id.clone()),
                    ],
                ));
            }
        }
        for old_field in &previous.fields {
            if !table.fields.iter().any(|field| field.id == old_field.id) {
                lines.push(mochi_i18n::message(
                    "ui.command_review.base_field_deleted",
                    &[("field", old_field.name.clone())],
                ));
            }
        }
    }
    for old_table in &before.tables {
        if !after.tables.iter().any(|table| table.id == old_table.id) {
            lines.push(mochi_i18n::message(
                "ui.command_review.base_table_deleted",
                &[("table", old_table.name.clone())],
            ));
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn base_field_name(
    previous: &mochi_core::base::BaseTable,
    current: &mochi_core::base::BaseTable,
    field_id: &str,
) -> String {
    current
        .fields
        .iter()
        .find(|field| field.id == field_id)
        .or_else(|| previous.fields.iter().find(|field| field.id == field_id))
        .map(|field| field.name.clone())
        .unwrap_or_else(|| field_id.to_owned())
}

fn base_record_field_changes(
    previous: &mochi_core::base::BaseTable,
    current: &mochi_core::base::BaseTable,
    old: &mochi_core::base::BaseRecord,
    new: &mochi_core::base::BaseRecord,
) -> Vec<String> {
    // 先按数据结构定义中的顺序排列，再补上记录中存在但没有对应字段定义的值。
    // 后者对旧快照很重要：删掉一列后，其旧值可能只留在之前的记录里，
    // 预览中仍必须能看到它。
    let mut field_ids = Vec::<String>::new();
    for field in previous.fields.iter().chain(current.fields.iter()) {
        if !field_ids.iter().any(|id| id == &field.id) {
            field_ids.push(field.id.clone());
        }
    }
    for field_id in old.values.keys().chain(new.values.keys()) {
        if !field_ids.iter().any(|id| id == field_id) {
            field_ids.push(field_id.clone());
        }
    }

    field_ids
        .into_iter()
        .filter_map(|field_id| {
            let old_value = old.values.get(&field_id);
            let new_value = new.values.get(&field_id);
            if old_value == new_value {
                return None;
            }
            let name = base_field_name(previous, current, &field_id);
            Some(match (old_value, new_value) {
                (Some(before), Some(after)) => mochi_i18n::message(
                    "ui.command_review.base_field_changed",
                    &[
                        ("field", name.clone()),
                        ("before", compact_json(before)),
                        ("after", compact_json(after)),
                    ],
                ),
                (Some(before), None) => mochi_i18n::message(
                    "ui.command_review.base_field_removed",
                    &[("field", name.clone()), ("before", compact_json(before))],
                ),
                (None, Some(after)) => mochi_i18n::message(
                    "ui.command_review.base_field_added",
                    &[("field", name.clone()), ("after", compact_json(after))],
                ),
                (None, None) => unreachable!("a field change needs an old or new value"),
            })
        })
        .collect()
}

fn compact_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "?".into())
}
pub fn layout(area: Rect) -> Layout {
    let title_extra = large_title_extra();
    let w = (area.width() - 32.0).min(720.0);
    let h = (area.height() - 32.0).min(540.0 + title_extra);
    let left = area.left + (area.width() - w) / 2.0;
    let top = area.top + (area.height() - h) / 2.0;
    let card = Rect::new(left, top, left + w, top + h);
    let field_top = top + 160.0 + title_extra;
    let field = Rect::new(
        left + 24.0,
        field_top,
        card.right - 24.0,
        (card.bottom - 82.0).max(field_top),
    );
    let button_width = ((w - 64.0) / 3.0).max(0.0);
    let button = |index: f32| {
        let x = left + 24.0 + index * (button_width + 8.0);
        Rect::new(x, card.bottom - 60.0, x + button_width, card.bottom - 20.0)
    };
    let mut entries = vec![
        (
            Rect::new(
                card.right - 164.0,
                top + 112.0 + title_extra,
                card.right - 24.0,
                top + 148.0 + title_extra,
            ),
            Hit::Copy,
        ),
        (button(0.0), Hit::Cancel),
        (button(1.0), Hit::Reject),
    ];
    if field.width() >= 120.0 && field.height() >= 80.0 {
        entries.push((button(2.0), Hit::Execute));
    }
    Layout {
        card,
        field,
        entries,
    }
}
pub fn paint(list: &mut DrawList, area: Rect, state: &mut State, p: &Palette) {
    let l = layout(area);
    list.modal_overlay(area, p);
    list.rounded_rect(l.card, 14.0, p.surface);
    list.rounded_border(l.card, 14.0, p.border);
    let icon_rect = Rect::new(
        l.card.left + 24.0,
        l.card.top + 18.0,
        l.card.left + 60.0,
        l.card.top + 54.0,
    );
    list.rounded_rect(icon_rect, 10.0, p.surface_muted);
    list.icon_centered(
        icon_rect,
        if state.conflict {
            super::icons::Icon::ALERT_TRIANGLE
        } else {
            super::icons::Icon::FILE_TEXT
        },
        20.0,
        if state.conflict {
            p.warning
        } else {
            p.foreground
        },
    );
    list.hline(
        l.card.left + 24.0,
        l.card.right - 24.0,
        l.card.top + 68.0 + large_title_extra(),
        p.border,
    );
    list.hline(
        l.card.left + 24.0,
        l.card.right - 24.0,
        l.card.bottom - 72.0,
        p.border,
    );
    list.push_clip(l.card);
    let title = if state.review_kind == ReviewKind::DocumentExport {
        mochi_i18n::text("ui.command_review.title_export").to_owned()
    } else if state.review_kind == ReviewKind::Script {
        mochi_i18n::text("ui.command_review.title_script").to_owned()
    } else if state.files.len() > 1 {
        let path = mochi_core::paths::to_forward_slashes(state.files[0].path());
        let name = path.rsplit('/').next().unwrap_or(path.as_str());
        mochi_i18n::message(
            "ui.command_review.title_grouped_changes",
            &[
                ("name", name.to_owned()),
                ("count", state.files.len().to_string()),
            ],
        )
    } else if state
        .file
        .as_ref()
        .is_some_and(|file| file.kind() == "block-edit")
    {
        mochi_i18n::text("ui.command_review.title_block_change").to_owned()
    } else if state.file.is_some() {
        mochi_i18n::text("ui.command_review.title_file_change").to_owned()
    } else {
        mochi_i18n::text("ui.command_review.title_command").to_owned()
    };
    list.text(
        Rect::new(
            l.card.left + 72.0,
            l.card.top + 20.0,
            l.card.right - 20.0,
            l.card.top + 50.0 + large_title_extra(),
        ),
        title,
        TextStyle::Large,
        p.foreground,
    );
    let warning = if state.can_force_overwrite() {
        mochi_i18n::text("ui.command_review.force_warning")
    } else if !state.error.is_empty() {
        state.error.as_str()
    } else if state.review_kind == ReviewKind::DocumentExport {
        mochi_i18n::text("ui.command_review.warning_export")
    } else if state.files.len() > 1 {
        mochi_i18n::text("ui.command_review.warning_grouped_changes")
    } else if state
        .file
        .as_ref()
        .is_some_and(|file| file.kind() == "block-edit")
    {
        mochi_i18n::text("ui.command_review.warning_block_change")
    } else if state.file.is_some() {
        mochi_i18n::text("ui.command_review.warning_file_change")
    } else if state.request.state == "interrupted" {
        mochi_i18n::text("ui.command_review.warning_interrupted")
    } else {
        mochi_i18n::text("ui.command_review.warning_command")
    };
    list.text(
        Rect::new(
            l.card.left + 24.0,
            l.card.top + 78.0 + large_title_extra(),
            l.card.right - 24.0,
            l.card.top + 108.0 + large_title_extra(),
        ),
        warning,
        TextStyle::Caption,
        if state.error.is_empty()
            && (state.file.is_some() || state.review_kind == ReviewKind::DocumentExport)
        {
            p.muted
        } else {
            p.danger
        },
    );
    state
        .field
        .paint_multiline_with_look(list, l.field, false, p, FieldLook::dialog(p));
    list.text(
        Rect::new(
            l.card.left + 24.0,
            l.card.top + 118.0 + large_title_extra(),
            l.card.right - 180.0,
            l.card.top + 146.0 + large_title_extra(),
        ),
        mochi_i18n::text("ui.command_review.preview_label"),
        TextStyle::Label,
        p.muted,
    );
    for (r, hit) in l.entries {
        let enabled = state.error.is_empty() || state.can_force_overwrite();
        let primary = hit == Hit::Execute && enabled;
        let destructive = primary
            && (state.can_force_overwrite() || state.review_kind == ReviewKind::ShellCommand);
        list.rounded_rect(
            r,
            8.0,
            if destructive {
                p.danger
            } else if primary {
                p.button_background(false)
            } else {
                p.surface_muted
            },
        );
        if !primary {
            list.rounded_border(r, 8.0, p.border);
        }
        let icon = match hit {
            Hit::Copy => super::icons::Icon::COPY,
            Hit::Cancel => super::icons::Icon::PAUSE,
            Hit::Reject => super::icons::Icon::X,
            Hit::Execute if state.can_force_overwrite() => super::icons::Icon::ALERT_TRIANGLE,
            Hit::Execute => super::icons::Icon::CHECK,
        };
        let foreground = if destructive {
            if super::theme::contrast(p.danger, 0xffffff)
                >= super::theme::contrast(p.danger, 0x000000)
            {
                0xffffff
            } else {
                0x000000
            }
        } else if primary {
            p.button_foreground()
        } else if hit == Hit::Execute && !enabled {
            p.muted
        } else {
            p.foreground
        };
        list.icon_centered(
            Rect::new(r.left + 10.0, r.top, r.left + 30.0, r.bottom),
            icon,
            16.0,
            foreground,
        );
        list.text_aligned(
            Rect::new(r.left + 32.0, r.top, r.right - 6.0, r.bottom),
            match hit {
                Hit::Copy => {
                    if state.review_kind == ReviewKind::Script {
                        mochi_i18n::text("ui.command_review.copy_script")
                    } else if state.review_kind == ReviewKind::DocumentExport {
                        mochi_i18n::text("ui.command_review.copy_export_details")
                    } else if state.file.is_some() {
                        mochi_i18n::text("ui.command_review.copy_change")
                    } else {
                        mochi_i18n::text("ui.command_review.copy_command")
                    }
                }
                Hit::Cancel => mochi_i18n::text("ui.command_review.cancel"),
                Hit::Reject => {
                    if state.files.len() > 1 {
                        mochi_i18n::text("ui.command_review.reject_all")
                    } else {
                        mochi_i18n::text("ui.command_review.reject")
                    }
                }
                Hit::Execute => {
                    if state.error.is_empty() {
                        if state.review_kind == ReviewKind::DocumentExport {
                            mochi_i18n::text("ui.command_review.approve_export")
                        } else if state.files.len() > 1 {
                            mochi_i18n::text("ui.command_review.approve_all")
                        } else {
                            mochi_i18n::text("ui.command_review.approve_and_run")
                        }
                    } else if state.can_force_overwrite() {
                        mochi_i18n::text("ui.command_review.force_overwrite")
                    } else if state.conflict {
                        mochi_i18n::text("ui.command_review.conflict_blocked")
                    } else {
                        mochi_i18n::text("ui.command_review.error_blocked")
                    }
                }
            },
            TextStyle::Label,
            foreground,
            super::draw::Align::Center,
        );
    }
    list.pop_clip();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_windows_cannot_blindly_approve_commands() {
        let l = layout(Rect::new(0.0, 0.0, 240.0, 200.0));
        assert!(!l.entries.iter().any(|(_, h)| *h == Hit::Execute));
        let l = layout(Rect::new(0.0, 0.0, 1200.0, 800.0));
        assert!(l.entries.iter().any(|(_, h)| *h == Hit::Execute));
    }

    #[test]
    fn document_group_review_lists_every_change_in_one_dialog() {
        let entry = |id: &str, block: &str, before: &str, after: &str| {
            mochi_core::ai::agent_inbox::InboxEntry::from_value(&serde_json::json!({
                "id": id,
                "operation": {
                    "kind": "block-edit",
                    "path": "D:/ws/note.md",
                    "title": "note.md",
                    "summary": format!("修改 {block}"),
                    "status": "pending",
                    "blockEdit": {
                        "blockId": block,
                        "oldText": before,
                        "newText": after
                    }
                }
            }))
            .unwrap()
        };
        let mut state = State::files(
            vec![
                entry("inbox-1", "block-a", "原文一", "新文一"),
                entry("inbox-2", "block-b", "原文二", "新文二"),
            ],
            Some("原始文档".into()),
            None,
        );
        assert_eq!(state.files.len(), 2);
        assert!(state.field.text().contains("共 2 项待批准修改"));
        assert!(state.field.text().contains("块：block-a"));
        assert!(state.field.text().contains("- 原文一"));
        assert!(state.field.text().contains("+ 新文二"));

        let mut list = DrawList::new();
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 1200.0, 800.0),
            &mut state,
            crate::ui::theme::tokens().palette(false),
        );
        let labels = list
            .cmds()
            .iter()
            .filter_map(|command| match command {
                crate::ui::draw::DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(labels.contains(&"note.md · 2 项修改"));
        assert!(labels.contains(&"全部拒绝"));
        assert!(labels.contains(&mochi_i18n::text("ui.command_review.approve_all")));
    }

    #[test]
    fn document_export_review_shows_request_details_and_uses_export_action() {
        let request = crate::export_requests::Request {
            id: "export-1".into(),
            source: "notes/日报.md".into(),
            output: "exports/日报.pdf".into(),
            format: "pdf".into(),
            content: Some("# 今日记录\n\n已完成".into()),
            created_at: 0,
            state: "pending".into(),
            session_id: Some("session-1".into()),
        };
        let mut state = State::document_export(request);
        assert_eq!(state.kind(), ReviewKind::DocumentExport);
        assert!(state.file.is_none());
        assert!(state.field.text().contains("源文件：notes/日报.md"));
        assert!(state.field.text().contains("导出格式：pdf"));
        assert!(state.field.text().contains("输出路径：exports/日报.pdf"));
        assert!(state.field.text().contains("内容快照：有"));
        assert!(state.field.text().contains("# 今日记录"));

        let mut list = DrawList::new();
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 1200.0, 800.0),
            &mut state,
            crate::ui::theme::tokens().palette(false),
        );
        let labels = list
            .cmds()
            .iter()
            .filter_map(|command| match command {
                crate::ui::draw::DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(labels.contains(&"导出前确认"));
        assert!(labels.contains(&mochi_i18n::text("ui.command_review.approve_export")));
        assert!(!labels.contains(&mochi_i18n::text("ui.command_review.approve_and_run")));

        let no_snapshot = crate::export_requests::Request {
            id: "export-2".into(),
            source: "notes/日报.md".into(),
            output: "exports/日报.html".into(),
            format: "html".into(),
            content: None,
            created_at: 0,
            state: "pending".into(),
            session_id: None,
        };
        assert!(State::new_document_export(no_snapshot)
            .field
            .text()
            .contains("内容快照：无"));
    }

    #[test]
    fn base_group_summary_includes_deleted_and_updated_fields() {
        let mut before = mochi_core::base::create_base_document();
        let table = &mut before.tables[0];
        let deleted_field =
            mochi_core::base::create_base_field(mochi_core::base::FieldType::Text, "待删除字段");
        let updated_field =
            mochi_core::base::create_base_field(mochi_core::base::FieldType::Text, "更新字段");
        let deleted_id = deleted_field.id.clone();
        let updated_id = updated_field.id.clone();
        table.fields.push(deleted_field);
        table.fields.push(updated_field);

        let mut old_record = mochi_core::base::BaseRecord {
            id: "record-1".into(),
            ..Default::default()
        };
        old_record
            .values
            .insert(deleted_id.clone(), serde_json::json!("旧值"));
        old_record
            .values
            .insert(updated_id.clone(), serde_json::json!("旧状态"));
        table.records.push(old_record);

        let mut after = before.clone();
        let record = &mut after.tables[0].records[0];
        record.values.remove(&deleted_id);
        record
            .values
            .insert(updated_id, serde_json::json!("新状态"));

        let previous_content = mochi_core::base::serialize_base_document(&before).unwrap();
        let content = mochi_core::base::serialize_base_document(&after).unwrap();
        let entry = mochi_core::ai::agent_inbox::InboxEntry::from_value(&serde_json::json!({
            "id": "mcb-review",
            "operation": {
                "kind": "overwrite",
                "path": "data.mcb",
                "status": "pending",
                "previousContent": previous_content,
                "content": content
            }
        }))
        .unwrap();

        let summary = base_change_summary(&entry).unwrap();
        assert!(
            summary.contains("待删除字段：\"旧值\" → 已删除"),
            "{summary}"
        );
        assert!(
            summary.contains("更新字段：\"旧状态\" → \"新状态\""),
            "{summary}"
        );
    }
}
