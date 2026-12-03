//! 范围提案只应用已核验的局部修改；兼容旧版展开为全文覆盖的提案。
use super::*;
use mochi_core::document_range::{self, PendingDocumentEdit};
use std::result::Result;

pub(super) fn proposal_disk_conflict(
    app: &App,
    entry: &InboxEntry,
    disk: Option<&[u8]>,
) -> Option<String> {
    app.shell
        .tabs()
        .iter()
        .find(|tab| {
            tab.path()
                .is_some_and(|path| same_approval_paths(path, Path::new(entry.path())))
        })
        .and_then(|tab| tab.buffer())
        .and_then(|buffer| {
            let text = disk.and_then(|bytes| std::str::from_utf8(bytes).ok());
            (!text.is_some_and(|text| buffer.matches_saved(text)))
                .then(|| mochi_i18n::text("app.file_approval.disk_changed").to_owned())
        })
}

pub(super) fn is_range_proposal(entry: &InboxEntry) -> bool {
    let raw = entry.to_value();
    entry.kind() == "overwrite"
        && (raw["operation"]["reason"] == "document-range"
            || raw["operation"].get("documentEdit").is_some())
}

fn legacy_edit(
    entry: &InboxEntry,
    baseline: &str,
    proposed: &str,
) -> Result<PendingDocumentEdit, String> {
    let old = document_range::normalize_text(baseline);
    let new = document_range::normalize_text(proposed);
    let old_lines = old.split('\n').collect::<Vec<_>>();
    let new_lines = new.split('\n').collect::<Vec<_>>();
    let mut prefix = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old_lines[prefix..]
        .iter()
        .rev()
        .zip(new_lines[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut old_end = old_lines.len() - suffix;
    let mut new_end = new_lines.len() - suffix;
    if prefix == old_end && prefix == new_end {
        return Err(mochi_i18n::text("app.file_approval.range_no_changes").into());
    }
    // 纯插入也必须依附一个现存原文行，不能把空串当成任意可写的位置。
    if prefix == old_end {
        if prefix > 0 {
            prefix -= 1;
        } else {
            old_end += 1;
            new_end += 1;
        }
    }
    // 保留原工具的范围替换语义。删除一段产生的空替换需要包含相邻锚点。
    if prefix == new_end {
        if prefix > 0 {
            prefix -= 1;
        } else if old_end < old_lines.len() && new_end < new_lines.len() {
            old_end += 1;
            new_end += 1;
        }
    }
    let old_text = old_lines[prefix..old_end].join("\n");
    Ok(PendingDocumentEdit {
        id: entry.id().into(),
        path: entry.path().into(),
        title: Some(entry.title().into()),
        start_line: prefix + 1,
        end_line: old_end,
        original_hash: document_range::hash_text(&old_text),
        old_text,
        new_text: new_lines[prefix..new_end].join("\n"),
        summary: entry.summary().into(),
        status: entry.status().into(),
        error: None,
        preserve_replacement_endings: false,
        exact_replacements: Vec::new(),
    })
}

fn range_proposal(entry: &InboxEntry) -> Result<PendingDocumentEdit, String> {
    if !is_range_proposal(entry) {
        return Err(mochi_i18n::text("app.file_approval.range_wrong_kind").into());
    }
    let baseline = entry
        .previous_content()
        .ok_or_else(|| mochi_i18n::text("app.file_approval.range_missing_snapshot"))?;
    let proposed = entry
        .content()
        .ok_or_else(|| mochi_i18n::text("app.file_approval.range_missing_content"))?;
    let raw = entry.to_value();
    let edit = if let Some(value) = raw["operation"].get("documentEdit") {
        serde_json::from_value::<PendingDocumentEdit>(value.clone()).map_err(|error| {
            mochi_i18n::message(
                "app.file_approval.range_invalid",
                &[("error", error.to_string())],
            )
        })?
    } else {
        legacy_edit(entry, baseline, proposed)?
    };
    if !same_approval_path(&edit.path, entry.path()) {
        return Err(mochi_i18n::text("app.file_approval.range_path_mismatch").into());
    }
    let expected = document_range::apply_document_edit(baseline, &edit)?;
    if document_range::normalize_text(&expected) != document_range::normalize_text(proposed) {
        return Err(mochi_i18n::text("app.file_approval.range_content_mismatch").into());
    }
    Ok(edit)
}

/// 只对能证明在共同前缀/后缀中的范围移动行号。中间存在增删行且无法
/// 可靠确定对应关系时拒绝，不搜索重复标题的第一次命中。
fn rebase_edit(
    baseline: &str,
    current: &str,
    edit: &PendingDocumentEdit,
) -> Result<PendingDocumentEdit, String> {
    let old = document_range::normalize_text(baseline);
    let now = document_range::normalize_text(current);
    let old_lines = old.split('\n').collect::<Vec<_>>();
    let now_lines = now.split('\n').collect::<Vec<_>>();
    let prefix = old_lines
        .iter()
        .zip(&now_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old_lines[prefix..]
        .iter()
        .rev()
        .zip(now_lines[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut rebased = edit.clone();
    if edit.start_line > old_lines.len() - suffix {
        let distance = old_lines.len() - edit.start_line;
        rebased.start_line = now_lines.len() - distance;
        rebased.end_line = rebased.start_line + edit.end_line - edit.start_line;
    } else if edit.end_line > prefix && old_lines.len() != now_lines.len() {
        return Err(mochi_i18n::text("app.file_approval.range_unmatched_edits").into());
    }
    document_range::validate_document_edit(current, &rebased)?;
    Ok(rebased)
}

pub(super) fn merge_range_proposals(
    entries: &[InboxEntry],
    current: &str,
) -> Result<String, String> {
    let first = entries
        .first()
        .ok_or_else(|| mochi_i18n::text("app.file_approval.range_group_empty"))?;
    let baseline = first
        .previous_content()
        .ok_or_else(|| mochi_i18n::text("app.file_approval.range_missing_snapshot"))?;
    let mut edits = entries
        .iter()
        .map(|entry| {
            if !same_approval_path(first.path(), entry.path())
                || entry.previous_content() != Some(baseline)
            {
                return Err(mochi_i18n::text("app.file_approval.range_group_mismatch").into());
            }
            range_proposal(entry)
        })
        .collect::<Result<Vec<_>, String>>()?;
    edits.sort_by_key(|edit| edit.start_line);
    if edits
        .windows(2)
        .any(|pair| pair[0].end_line >= pair[1].start_line)
    {
        return Err(mochi_i18n::text("app.file_approval.range_overlapping_edits").into());
    }
    let mut edits = edits
        .iter()
        .map(|edit| rebase_edit(baseline, current, edit))
        .collect::<Result<Vec<_>, _>>()?;
    edits.sort_by_key(|edit| edit.start_line);
    if edits
        .windows(2)
        .any(|pair| pair[0].end_line >= pair[1].start_line)
    {
        return Err(mochi_i18n::text("app.file_approval.range_rebased_overlap").into());
    }
    let mut merged = current.to_owned();
    for edit in edits.iter().rev() {
        merged = document_range::apply_document_edit(&merged, edit)?;
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(
        id: &str,
        baseline: &str,
        start: usize,
        replacement: &str,
        metadata: bool,
    ) -> InboxEntry {
        let old_text = document_range::line_range_text(baseline, start, start);
        let edit = PendingDocumentEdit {
            id: id.into(),
            path: "note.mc".into(),
            title: None,
            start_line: start,
            end_line: start,
            original_hash: document_range::hash_text(&old_text),
            old_text,
            new_text: replacement.into(),
            summary: "调整标题".into(),
            status: "pending".into(),
            error: None,
            preserve_replacement_endings: false,
            exact_replacements: Vec::new(),
        };
        let mut raw = json!({"id": id, "createdAt": 0, "operation": {
            "id": id, "kind": "overwrite", "path": "note.mc", "reason": "document-range",
            "previousContent": baseline, "content": document_range::apply_document_edit(baseline, &edit).unwrap(),
            "title": "note", "summary": "调整标题", "status": "pending",
        }});
        if metadata {
            raw["operation"]["documentEdit"] = json!(edit);
        }
        InboxEntry::from_value(&raw).unwrap()
    }

    #[test]
    fn three_ranges_merge_in_reverse_input_order_without_losing_line_insertions() {
        let baseline = "标题\r\n# 场景一\r\n## 词汇\r\n# 场景二\r\n## 词汇\r\n末尾";
        let entries = [
            entry("last", baseline, 5, "### 第二组词汇", true),
            entry("first", baseline, 1, "# 标题\n新增说明", true),
            entry("middle", baseline, 3, "### 第一组词汇", true),
        ];
        assert_eq!(merge_range_proposals(&entries, baseline).unwrap(),
            "# 标题\r\n新增说明\r\n# 场景一\r\n### 第一组词汇\r\n# 场景二\r\n### 第二组词汇\r\n末尾");
    }

    #[test]
    fn legacy_overwrite_recovery_preserves_an_already_approved_title_and_other_edits() {
        let baseline = "标题\n# 场景一\n## 词汇\n# 场景二\n## 词汇\n末尾";
        let entries = [
            entry("scene", baseline, 2, "## 场景一", false),
            entry("words", baseline, 5, "### 第二组词汇", false),
        ];
        let current = "# 已批准标题\n# 场景一\n## 词汇\n# 场景二\n## 词汇\n用户修改的末尾";
        assert_eq!(
            merge_range_proposals(&entries, current).unwrap(),
            "# 已批准标题\n## 场景一\n## 词汇\n# 场景二\n### 第二组词汇\n用户修改的末尾"
        );
    }

    #[test]
    fn thirty_six_legacy_changes_preserve_the_first_of_thirty_seven_approved_changes() {
        let mut lines = vec!["文档标题".to_owned()];
        for scene in 1..=12 {
            lines.extend([
                format!("# 场景 {scene:02}"),
                "## 重点词汇与表达".into(),
                "## 可套用句型".into(),
            ]);
        }
        let baseline = lines.join("\n");
        let title = entry("title", &baseline, 1, "# 文档标题", false);
        let current = merge_range_proposals(&[title], &baseline).unwrap();
        let mut remaining = Vec::new();
        for scene in 1..=12 {
            let start = 2 + (scene - 1) * 3;
            remaining.push(entry(
                &format!("scene-{scene}"),
                &baseline,
                start,
                &format!("## 场景 {scene:02}"),
                false,
            ));
            remaining.push(entry(
                &format!("words-{scene}"),
                &baseline,
                start + 1,
                "### 重点词汇与表达",
                false,
            ));
            remaining.push(entry(
                &format!("phrases-{scene}"),
                &baseline,
                start + 2,
                "### 可套用句型",
                false,
            ));
        }
        remaining.reverse();
        let merged = merge_range_proposals(&remaining, &current).unwrap();
        let result = merged.lines().collect::<Vec<_>>();
        assert_eq!(result[0], "# 文档标题");
        for scene in 1..=12 {
            let start = 1 + (scene - 1) * 3;
            assert_eq!(result[start], format!("## 场景 {scene:02}"));
            assert_eq!(result[start + 1], "### 重点词汇与表达");
            assert_eq!(result[start + 2], "### 可套用句型");
        }
    }

    #[test]
    fn a_prior_line_insertion_rebases_repeated_headings_using_the_unchanged_suffix() {
        let baseline = "标题\n# 场景一\n## 词汇\n# 场景二\n## 词汇";
        let current = "# 标题\n新增说明\n# 场景一\n## 词汇\n# 场景二\n## 词汇";
        assert_eq!(
            merge_range_proposals(&[entry("words", baseline, 5, "### 第二组", true)], current)
                .unwrap(),
            "# 标题\n新增说明\n# 场景一\n## 词汇\n# 场景二\n### 第二组"
        );
    }

    #[test]
    fn overlapping_changed_targets_mismatched_baselines_and_forged_metadata_are_refused() {
        let baseline = "标题\n# 场景一\n## 词汇\n末尾";
        let first = entry("one", baseline, 3, "### 词汇", true);
        assert!(merge_range_proposals(&[first.clone(), first.clone()], baseline).is_err());
        assert!(merge_range_proposals(
            std::slice::from_ref(&first),
            &baseline.replace("## 词汇", "用户改过的词汇")
        )
        .is_err());
        let different = entry(
            "two",
            "新标题\n# 场景一\n## 词汇\n末尾",
            2,
            "## 场景一",
            true,
        );
        assert!(merge_range_proposals(&[first.clone(), different], baseline).is_err());
        let mut forged = first.to_value();
        forged["operation"]["documentEdit"]["originalHash"] = json!("forged");
        assert!(
            merge_range_proposals(&[InboxEntry::from_value(&forged).unwrap()], baseline).is_err()
        );
    }

    #[test]
    fn sequential_legacy_approvals_write_merged_text_instead_of_stale_full_content() {
        let root_dir = tempfile::Builder::new()
            .prefix("mochi-range-approval-")
            .tempdir()
            .unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let baseline = "标题\r\n# 场景一\r\n## 词汇\r\n末尾";
            let path = root.join("note.mc");
            std::fs::write(&path, baseline).unwrap();
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.setup_ai(HWND::default(), &root);
            assert!(app.shell.open_file(&path));
            let service = mochi_core::ai::agent_inbox::AgentInboxService::new(&root);
            let enqueue = |id, line, replacement| {
                let mut operation =
                    entry(id, baseline, line, replacement, false).to_value()["operation"].clone();
                operation["path"] = json!(path.to_string_lossy());
                service.add(operation, None, Some("范围回归测试")).unwrap()
            };
            let first = enqueue("first", 1, "# 标题\n新增说明");
            let second = enqueue("second", 3, "### 词汇");
            app.approve_file_proposals(vec![first]);
            app.drain_document_approval_backup_for_tests();
            assert!(app.commands.review.is_none(), "{}", app.state.status_text);
            app.approve_file_proposals(vec![second]);
            app.drain_document_approval_backup_for_tests();
            assert!(app.commands.review.is_none(), "{}", app.state.status_text);
            let expected = "# 标题\r\n新增说明\r\n# 场景一\r\n### 词汇\r\n末尾";
            assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
            assert_eq!(app.current_proposal_text(&path).unwrap(), expected);
            assert!(service.list_pending().is_empty());
        }
        let resolved = root.canonicalize().unwrap();
        let temporary = std::env::temp_dir().canonicalize().unwrap();
        assert!(
            resolved.starts_with(&temporary)
                && resolved.file_name().is_some_and(|name| name
                    .to_string_lossy()
                    .starts_with("mochi-range-approval-"))
        );
    }
}
