//! 校验范围后交给宿主，按权限与执行模式提交提案或应用；冲突时拒绝覆盖。

use std::sync::Arc;

#[cfg(test)]
use serde_json::json;

use super::host::{resolve_workspace_path, ResolveOptions, ToolHost};
use super::{ToolArgs, ToolExecutor, ToolOutcome};
use crate::ai::permission::AiToolAction;
use crate::document_range::{self, ExactTextReplacement, PendingDocumentEdit};
use crate::{jstime, paths};

const TOOL_NAME: &str = "document_range_propose_edit";
const MAX_BATCH_EDITS: usize = 128;

struct RangeChange {
    start_line: usize,
    end_line: usize,
    old_text: String,
    new_text: String,
    preserve_replacement_endings: bool,
    exact_replacements: Vec<ExactTextReplacement>,
}

fn line_argument(args: &ToolArgs, key: &str) -> Result<usize, String> {
    args.i64_opt(key)
        .filter(|line| *line > 0)
        .and_then(|line| usize::try_from(line).ok())
        .ok_or_else(|| format!("{key} 必须是从 1 开始的正整数行号"))
}

fn text_mismatch(content: &str, start_line: usize, end_line: usize, expected: &str) -> String {
    let total_lines = document_range::line_count(content);
    let old_lines = document_range::line_count(expected);
    let mut message = format!(
        "指定行范围的原文与 oldText 不一致：当前文档共 {total_lines} 行，startLine={start_line}, endLine={end_line}，oldText 共 {old_lines} 行。"
    );
    // 只在指定起点核验完整原文，不搜索其他位置、不擅自扩大修改范围。
    if let Some(candidate_end) = start_line.checked_add(old_lines - 1).filter(|end| {
        *end <= total_lines
            && document_range::line_range_text(content, start_line, *end)
                == document_range::normalize_text(expected)
    }) {
        message.push_str(&format!(
            "oldText 与 startLine={start_line}, endLine={candidate_end} 的完整源码一致。"
        ));
    }
    message.push_str("本次未修改文档。若长文复制导致 oldText 不匹配，可用本次目标范围读取返回的 originalHash 作 hash-only 校验，或只读取目标附近的短片段再复制精确 oldText；不要估算行号、把行号前缀写入 oldText 或重抄整篇文档。");
    message
}

fn parse_change(content: &str, args: &ToolArgs, batch: bool) -> Result<RangeChange, String> {
    let start_line = line_argument(args, "startLine")?;
    let end_line = line_argument(args, "endLine")?;
    if end_line < start_line {
        return Err("endLine 不能小于 startLine".into());
    }
    let count = document_range::line_count(content);
    if start_line > count || end_line > count {
        return Err(format!("指定行范围超出文档长度：当前文档共 {count} 行，startLine={start_line}, endLine={end_line}；本次未修改文档，请用 file_read 重新读取并采用返回的行号。"));
    }
    let old_text = document_range::line_range_text(content, start_line, end_line);
    let supplied_old = args
        .get("oldText")
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| "oldText 必须是字符串，空白行请传空字符串".to_owned())
        })
        .transpose()?;
    if supplied_old.is_none() && args.get("originalHash").is_none() {
        return Err(if batch {
            "批量范围修改的每一项必须提供 oldText 或 originalHash；长文复制困难时可使用读取工具返回的范围哈希".into()
        } else {
            "范围修改必须提供 oldText 或 originalHash；长文复制困难时可使用读取工具返回的范围哈希"
                .into()
        });
    }
    if let Some(expected) = supplied_old {
        if document_range::normalize_text(expected) != old_text {
            return Err(text_mismatch(content, start_line, end_line, expected));
        }
    }
    if let Some(value) = args.get("originalHash") {
        let expected = value
            .as_str()
            .filter(|hash| !hash.is_empty())
            .ok_or_else(|| "originalHash 必须是非空的原文哈希字符串".to_owned())?;
        if expected != document_range::hash_text(&old_text) {
            return Err("指定行范围的 originalHash 不匹配，请重新读取目标范围".into());
        }
    }
    // 缺参数不能隐式变成删除；显式空字符串仍是有效替换。
    let replacement = args
        .get("replacement")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "缺少字符串参数 replacement，删除范围请显式传空字符串".to_owned())?;
    Ok(RangeChange {
        start_line,
        end_line,
        old_text,
        new_text: replacement.to_owned(),
        preserve_replacement_endings: false,
        exact_replacements: Vec::new(),
    })
}

fn prepare_change(content: &str, args: &ToolArgs) -> Result<RangeChange, String> {
    if args.get("replacements").is_some() {
        return prepare_replacements(content, args);
    }
    let Some(batch) = args.get("edits") else {
        return parse_change(content, args, false);
    };
    if [
        "startLine",
        "endLine",
        "replacement",
        "oldText",
        "originalHash",
        "replacements",
    ]
    .iter()
    .any(|key| args.get(key).is_some())
    {
        return Err("edits 批量参数不能与顶层单项范围参数或 replacements 混用".into());
    }
    let items = batch
        .as_array()
        .filter(|items| !items.is_empty() && items.len() <= MAX_BATCH_EDITS)
        .ok_or_else(|| format!("edits 必须是含 1 至 {MAX_BATCH_EDITS} 项的数组"))?;
    let mut changes = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            if !item.is_object() || item.get("path").is_some() || item.get("edits").is_some() {
                return Err(format!("edits[{index}] 必须是同一目标文档的范围对象"));
            }
            parse_change(content, &ToolArgs::from_value(item.clone()), true)
                .map_err(|error| format!("edits[{index}]: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    changes.sort_by_key(|change| change.start_line);
    if changes
        .windows(2)
        .any(|pair| pair[0].end_line >= pair[1].start_line)
    {
        return Err("批量修改的行范围不能重叠，请合并重叠范围后重试".into());
    }
    let start_line = changes.first().unwrap().start_line;
    let end_line = changes.last().unwrap().end_line;
    let old_text = document_range::line_range_text(content, start_line, end_line);
    let mut new_text = old_text.clone();
    // 全部行号都来自同一快照。倒序替换，前面的增删行不会影响后面的位置。
    for change in changes.iter().rev() {
        new_text = document_range::replace_line_range(
            &new_text,
            change.start_line - start_line + 1,
            change.end_line - start_line + 1,
            &change.new_text,
        );
    }
    Ok(RangeChange {
        start_line,
        end_line,
        old_text,
        new_text,
        preserve_replacement_endings: false,
        exact_replacements: Vec::new(),
    })
}

fn prepare_replacements(content: &str, args: &ToolArgs) -> Result<RangeChange, String> {
    if ["startLine", "endLine", "replacement", "oldText", "edits"]
        .iter()
        .any(|key| args.get(key).is_some())
    {
        return Err("replacements 批量参数不能与 edits 或顶层行范围参数混用".into());
    }
    let expected_hash = args
        .get("originalHash")
        .and_then(serde_json::Value::as_str)
        .filter(|hash| !hash.is_empty())
        .ok_or_else(|| {
            "replacements 模式必须提供全文 originalHash；请使用同一次全文读取返回的哈希".to_owned()
        })?;
    let actual_hash = document_range::hash_text(&document_range::normalize_text(content));
    if expected_hash != actual_hash {
        return Err("全文 originalHash 已过期或不匹配，本次未修改文档；请重新读取目标后按新的原文哈希提交 replacements".into());
    }
    let rules = args
        .get("replacements")
        .and_then(serde_json::Value::as_array)
        .filter(|rules| !rules.is_empty() && rules.len() <= MAX_BATCH_EDITS)
        .ok_or_else(|| format!("replacements 必须是含 1 至 {MAX_BATCH_EDITS} 项的数组"))?;
    let mut exact_replacements = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        if !rule.is_object()
            || rule.as_object().unwrap().keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "oldText" | "replacement" | "expectedOccurrences"
                )
            })
        {
            return Err(format!(
                "replacements[{index}] 只接受 oldText、replacement、expectedOccurrences"
            ));
        }
        let old_text = rule
            .get("oldText")
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("replacements[{index}].oldText 必须是非空精确子串"))?;
        let replacement = rule
            .get("replacement")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                format!("replacements[{index}].replacement 必须是字符串，删除请显式传空字符串")
            })?;
        let expected_occurrences = match rule.get("expectedOccurrences") {
            None => 1,
            Some(value) => value
                .as_u64()
                .filter(|count| *count > 0)
                .and_then(|count| usize::try_from(count).ok())
                .ok_or_else(|| format!("replacements[{index}].expectedOccurrences 必须是正整数"))?,
        };
        let actual_occurrences = document_range::exact_text_occurrence_count(content, old_text);
        if actual_occurrences != expected_occurrences {
            return Err(format!(
                "replacements[{index}] 期望匹配 {expected_occurrences} 次，当前快照命中 {actual_occurrences} 次；本次未修改文档。请读取目标附近的短片段，核对精确 oldText 与数量后重试。"
            ));
        }
        exact_replacements.push(ExactTextReplacement {
            old_text: old_text.to_owned(),
            replacement: replacement.to_owned(),
            expected_occurrences,
        });
    }
    let new_text = document_range::apply_exact_text_replacements(content, &exact_replacements)
        .map_err(|error| format!("{error}；本次未修改文档，请合并重叠规则后重试"))?;
    Ok(RangeChange {
        start_line: 1,
        end_line: document_range::line_count(content),
        old_text: content.to_owned(),
        new_text,
        preserve_replacement_endings: true,
        exact_replacements,
    })
}

pub struct RangeEditToolExecutor {
    host: Arc<dyn ToolHost>,
}

impl RangeEditToolExecutor {
    pub fn new(host: Arc<dyn ToolHost>) -> Self {
        Self { host }
    }

    /// 目标文档：提供 path 时使用指定路径，否则取当前活动文档。
    /// 相对路径以工作区根目录为基准（`fallback_to_selection: false`），
    /// 防止局部编辑落到当前选中的知识库下导致定位错误。
    fn resolve(&self, args: &ToolArgs) -> Result<String, String> {
        let input = match args.str_opt("path") {
            Some(path) => path.to_owned(),
            None => {
                self.host
                    .active_document()
                    .ok_or("当前没有打开的活动文档")?
                    .path
            }
        };
        resolve_workspace_path(
            self.host.as_ref(),
            Some(&input),
            ResolveOptions {
                fallback_to_selection: false,
                allow_mochi_dir: false,
            },
        )
    }
}

impl ToolExecutor for RangeEditToolExecutor {
    fn handles(&self, name: &str) -> bool {
        name == TOOL_NAME
    }

    fn required_actions(
        &self,
        _name: &str,
        args: &ToolArgs,
    ) -> Vec<(AiToolAction, Option<String>)> {
        // 宿主可能提交提案或在自动模式下应用，两种路径都按写入权限把关。
        vec![(AiToolAction::WriteFile, self.resolve(args).ok())]
    }

    fn call(&self, name: &str, args: &ToolArgs) -> ToolOutcome {
        if name != TOOL_NAME {
            return Err(format!("未知的文档编辑工具: {name}"));
        }

        let target = self.resolve(args)?;
        let content = self
            .host
            .read_document_text(&target)
            .map_err(|e| format!("读取文档失败: {e}"))?;

        let change = prepare_change(&content, args)?;

        let edit = PendingDocumentEdit {
            id: format!("edit-{}-{}", jstime::now_millis(), paths::random_base36(6)),
            title: Some(basename(&target)),
            path: target,
            start_line: change.start_line,
            end_line: change.end_line,
            original_hash: document_range::hash_text(&document_range::normalize_text(
                &change.old_text,
            )),
            old_text: change.old_text,
            new_text: change.new_text,
            summary: args
                .str_opt("summary")
                .map(str::to_owned)
                .unwrap_or_else(|| "局部修改建议".to_owned()),
            status: "pending".into(),
            error: None,
            preserve_replacement_endings: change.preserve_replacement_endings,
            exact_replacements: change.exact_replacements,
        };

        self.host.propose_document_edit(edit)
    }
}

fn basename(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::models::{AiToolCall, AiToolFunction};
    use crate::ai::permission::{AiPermissionLevel, AiPermissionService};
    use crate::ai::tools::host::ActiveDocument;
    use crate::ai::tools::ToolRegistry;
    use serde_json::Value;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const DOC: &str = "# 标题\n第一段\n第二段\n第三段";

    struct DocHost {
        root: PathBuf,
        active: Option<ActiveDocument>,
        selected: Option<PathBuf>,
        proposals: Arc<AtomicUsize>,
    }

    impl ToolHost for DocHost {
        fn workspace_root(&self) -> &Path {
            &self.root
        }
        fn active_document(&self) -> Option<ActiveDocument> {
            self.active.clone()
        }
        fn selected_knowledge_base(&self) -> Option<PathBuf> {
            self.selected.clone()
        }
        fn propose_document_edit(&self, edit: PendingDocumentEdit) -> ToolOutcome {
            self.proposals.fetch_add(1, Ordering::Relaxed);
            Ok(json!({"pendingEdit": edit}))
        }
    }

    struct Fixture {
        registry: ToolRegistry,
        proposals: Arc<AtomicUsize>,
        root: crate::test_support::TempWorkspace,
    }

    impl Fixture {
        fn run(&self, args: Value) -> Value {
            let call = AiToolCall {
                id: "c".into(),
                kind: "function".into(),
                function: AiToolFunction {
                    name: TOOL_NAME.into(),
                    arguments: args.to_string(),
                },
            };
            serde_json::from_str(&self.registry.execute(&call)).unwrap()
        }
        fn ok(&self, mut args: Value) -> Value {
            // Supply the range hash a real caller gets from file_read when a
            // test intentionally exercises the hash-only path.
            if args["startLine"].is_number()
                && args["endLine"].is_number()
                && args.get("oldText").is_none()
                && args.get("originalHash").is_none()
            {
                let content = std::fs::read_to_string(self.abs("知识库/笔记.md")).unwrap();
                let old = document_range::line_range_text(
                    &content,
                    args["startLine"].as_u64().unwrap() as usize,
                    args["endLine"].as_u64().unwrap() as usize,
                );
                args["originalHash"] = json!(document_range::hash_text(&old));
            }
            let out = self.run(args);
            assert_eq!(out["ok"], true, "{out}");
            out["data"]["pendingEdit"].clone()
        }
        fn err(&self, args: Value) -> String {
            let out = self.run(args);
            assert_eq!(out["ok"], false, "{out}");
            out["error"].as_str().unwrap().to_owned()
        }
        fn abs(&self, rel: &str) -> String {
            format!("{}/{rel}", crate::paths::forward_slash_path(&self.root))
        }
    }

    fn fixture(tag: &str, active: bool) -> Fixture {
        let root = crate::test_support::TempWorkspace::tagged("mochi-rangetool", tag);

        std::fs::create_dir_all(root.join("知识库")).unwrap();
        let fwd = crate::paths::forward_slash_path(&root);
        std::fs::write(root.join("知识库").join("笔记.md"), DOC).unwrap();
        let proposals = Arc::new(AtomicUsize::new(0));

        let host = Arc::new(DocHost {
            root: PathBuf::from(&fwd),
            active: active.then(|| ActiveDocument {
                id: "tab-1".into(),
                title: "笔记.md".into(),
                path: format!("{fwd}/知识库/笔记.md"),
                is_dirty: false,
            }),
            // 故意选中一个知识库：相对路径不该以它为基准
            selected: Some(PathBuf::from(format!("{fwd}/知识库"))),
            proposals: Arc::clone(&proposals),
        });
        let perms = Arc::new(AiPermissionService::new(&root));
        let registry = ToolRegistry::new(perms).with(Arc::new(RangeEditToolExecutor::new(host)));
        Fixture {
            root,
            registry,
            proposals,
        }
    }

    #[test]
    fn proposal_carries_the_original_text_and_hash() {
        let f = fixture("basic", false);
        let edit = f.ok(json!({
            "path": "知识库/笔记.md", "startLine": 3, "endLine": 3,
            "replacement": "改过的第二段", "summary": "润色第二段",
        }));

        assert_eq!(edit["oldText"], "第二段");
        assert_eq!(edit["newText"], "改过的第二段");
        assert_eq!(edit["summary"], "润色第二段");
        assert_eq!(edit["startLine"], 3);
        assert_eq!(edit["endLine"], 3);
        assert_eq!(edit["status"], "pending");
        assert_eq!(edit["title"], "笔记.md");
        assert_eq!(
            edit["originalHash"],
            document_range::hash_text("第二段"),
            "指纹必须是原文的，冲突检测全靠它"
        );
        assert!(edit["id"].as_str().unwrap().starts_with("edit-"));
    }

    /// 只产出提案，绝不落盘。
    #[test]
    fn the_document_is_left_untouched() {
        let f = fixture("no-write", false);
        f.ok(json!({
            "path": "知识库/笔记.md", "startLine": 1, "endLine": 4,
            "replacement": "全删了", "summary": "清空",
        }));
        assert_eq!(
            std::fs::read_to_string(f.abs("知识库/笔记.md")).unwrap(),
            DOC
        );
    }

    #[test]
    fn multi_line_ranges_are_inclusive() {
        let f = fixture("range", false);
        let edit = f.ok(json!({
            "path": "知识库/笔记.md", "startLine": 2, "endLine": 3,
            "replacement": "合并成一段", "summary": "合并",
        }));
        assert_eq!(edit["oldText"], "第一段\n第二段");
    }

    #[test]
    fn it_falls_back_to_the_active_document() {
        let f = fixture("active", true);
        let edit = f.ok(json!({
            "startLine": 1, "endLine": 1, "replacement": "# 新标题", "summary": "改标题",
        }));
        assert_eq!(edit["oldText"], "# 标题");
        assert!(edit["path"].as_str().unwrap().ends_with("知识库/笔记.md"));
    }

    #[test]
    fn without_a_path_or_active_document_it_fails() {
        let f = fixture("no-doc", false);
        assert!(f
            .err(json!({ "startLine": 1, "endLine": 1, "replacement": "x", "summary": "s" }))
            .contains("活动文档"));
    }

    /// 相对路径以工作区根为基准，不跟着"当前选中的知识库"跑。
    #[test]
    fn relative_paths_resolve_from_the_workspace_root() {
        let f = fixture("base", false);
        // 若以选中的「知识库」为基准，这里会去找 知识库/知识库/笔记.md 而失败
        let edit = f.ok(json!({
            "path": "知识库/笔记.md", "startLine": 1, "endLine": 1,
            "replacement": "x", "summary": "s",
        }));
        assert!(edit["path"].as_str().unwrap().ends_with("/知识库/笔记.md"));
    }

    #[test]
    fn ranges_past_the_end_are_refused() {
        let f = fixture("oob", false);
        let err = f.err(json!({
            "path": "知识库/笔记.md", "startLine": 99, "endLine": 100,
            "replacement": "x", "summary": "s",
        }));
        assert!(err.contains("超出文档长度"), "{err}");
    }

    #[test]
    fn an_over_long_end_line_is_refused() {
        let f = fixture("clamp", false);
        let err = f.err(json!({
            "path": "知识库/笔记.md", "startLine": 3, "endLine": 999,
            "replacement": "x", "summary": "s",
        }));
        assert!(err.contains("超出文档长度"), "{err}");
    }

    #[test]
    fn a_missing_replacement_cannot_silently_delete_the_range() {
        let f = fixture("defaults", false);
        let err = f.err(
            json!({ "path": "知识库/笔记.md", "startLine": 2, "endLine": 2, "oldText": "第一段" }),
        );
        assert!(err.contains("replacement"), "{err}");
        assert_eq!(f.proposals.load(Ordering::Relaxed), 0);
        let edit = f.ok(json!({
            "path": "知识库/笔记.md", "startLine": 2, "endLine": 2, "replacement": "",
        }));
        assert_eq!(edit["newText"], "");
    }

    #[test]
    fn supplied_original_text_and_hash_are_checked_before_enqueueing() {
        let f = fixture("snapshots", false);
        for args in [
            json!({"oldText": "其他段落"}),
            json!({"originalHash": "incorrect"}),
            json!({"oldText": 3}),
            json!({"originalHash": ""}),
        ] {
            let mut args = args;
            let object = args.as_object_mut().unwrap();
            object.insert("path".into(), json!("知识库/笔记.md"));
            object.insert("startLine".into(), json!(2));
            object.insert("endLine".into(), json!(2));
            object.insert("replacement".into(), json!("新段落"));
            f.err(args);
        }
        assert_eq!(f.proposals.load(Ordering::Relaxed), 0);
        f.ok(json!({
            "path": "知识库/笔记.md", "startLine": 2, "endLine": 3,
            "oldText": "第一段\r\n第二段", "originalHash": document_range::hash_text("第一段\n第二段"),
            "replacement": "新段落",
        }));
        assert_eq!(f.proposals.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn miscounted_full_document_edits_report_the_verified_end_without_writing() {
        let f = fixture("miscounted-template", false);
        let content = (1..=139)
            .map(|line| format!("模板第 {line} 行"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(f.abs("知识库/笔记.md"), &content).unwrap();
        for end in [111, 109] {
            let error = f.err(json!({
                "path": "知识库/笔记.md", "startLine": 1, "endLine": end,
                "oldText": content, "replacement": "# 精简模板",
            }));
            assert!(error.contains("当前文档共 139 行"), "{error}");
            assert!(error.contains("oldText 共 139 行"), "{error}");
            assert!(
                error.contains("oldText 与 startLine=1, endLine=139 的完整源码一致"),
                "{error}"
            );
        }
        assert_eq!(f.proposals.load(Ordering::Relaxed), 0);
        assert_eq!(
            std::fs::read_to_string(f.abs("知识库/笔记.md")).unwrap(),
            content
        );
        let read = super::super::document_read::read_document(
            &content,
            &ToolArgs::from_value(json!({"includeLineNumbers": true})),
        )
        .unwrap()
        .into_value();
        assert_eq!(read["endLine"], 139);
        let edit: PendingDocumentEdit = serde_json::from_value(f.ok(json!({
            "path": "知识库/笔记.md", "startLine": read["startLine"], "endLine": read["endLine"],
            "oldText": read["content"], "originalHash": read["originalHash"],
            "replacement": "# 精简模板",
        })))
        .unwrap();
        assert_eq!(
            document_range::apply_document_edit(&content, &edit).unwrap(),
            "# 精简模板"
        );
    }

    #[test]
    fn read_ranges_round_trip_through_edit_validation_and_keep_unrelated_source() {
        for (source, start, end, result) in [
            ("", 1, 1, "新正文"),
            (
                "序言\r\n# 😀 标题\r正文\n\n尾声",
                2,
                4,
                "序言\r\n新正文\n尾声",
            ),
            ("序言\r\n正文\r\n", 3, 3, "序言\r\n正文\r\n新正文"),
        ] {
            let mut args = super::super::document_read::read_document(
                source,
                &ToolArgs::from_value(json!({"startLine": start, "endLine": end})),
            )
            .unwrap()
            .into_value();
            args["oldText"] = args["content"].clone();
            args["replacement"] = json!("新正文");
            let change = parse_change(source, &ToolArgs::from_value(args), false).unwrap();
            let edit = PendingDocumentEdit {
                id: "read-edit".into(),
                path: "note.mc".into(),
                title: None,
                start_line: change.start_line,
                end_line: change.end_line,
                original_hash: document_range::hash_text(&change.old_text),
                old_text: change.old_text,
                new_text: change.new_text,
                summary: "替换读取范围".into(),
                status: "pending".into(),
                error: None,
                preserve_replacement_endings: false,
                exact_replacements: Vec::new(),
            };
            assert_eq!(
                document_range::apply_document_edit(source, &edit).unwrap(),
                result
            );
        }
    }

    #[test]
    fn mismatch_diagnostics_do_not_relocate_stale_or_duplicate_text() {
        for (content, start, end, expected) in [
            ("# 开头\n新正文\n# 重复\n旧正文", 2, 3, "旧正文"),
            ("# 标题\n正文\n# 标题\n正文", 2, 2, "# 标题\n正文"),
            ("# 标题\n正文", 1, 1, "# 标题\n正文\n不存在"),
        ] {
            let error = parse_change(content, &ToolArgs::from_value(json!({
                "startLine": start, "endLine": end, "oldText": expected, "replacement": "新正文",
            })), false).err().unwrap();
            assert!(!error.contains("的完整源码一致"), "{error}");
            assert!(error.contains("本次未修改文档"), "{error}");
        }
    }

    #[test]
    fn mismatch_diagnostics_count_blank_lines_and_normalize_line_endings() {
        let content = "前言\r\n# 标题\r正文\n\n";
        let error = parse_change(
            content,
            &ToolArgs::from_value(json!({
                "startLine": 2, "endLine": 3,
                "oldText": "# 标题\r\n正文\r\n\r\n", "replacement": "新正文",
            })),
            true,
        )
        .err()
        .unwrap();
        assert!(error.contains("当前文档共 5 行"), "{error}");
        assert!(error.contains("oldText 共 4 行"), "{error}");
        assert!(
            error.contains("startLine=2, endLine=5 的完整源码一致"),
            "{error}"
        );
    }

    #[test]
    fn invalid_line_numbers_are_not_silently_repaired() {
        let f = fixture("invalid-lines", false);
        for (start, end) in [
            (json!(0), json!(1)),
            (json!(-1), json!(1)),
            (json!(2), json!(1)),
            (json!(1.5), json!(2)),
            (json!("not a line"), json!(2)),
        ] {
            f.err(json!({
                "path": "知识库/笔记.md", "startLine": start, "endLine": end,
                "replacement": "新段落",
            }));
        }
        for missing in ["startLine", "endLine"] {
            let mut args = json!({
                "path": "知识库/笔记.md", "startLine": 1, "endLine": 1, "replacement": "新段落",
            });
            args.as_object_mut().unwrap().remove(missing);
            assert!(f.err(args).contains(missing));
        }
        assert_eq!(f.proposals.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_batch_uses_one_snapshot_and_enqueues_one_combined_proposal() {
        let f = fixture("batch", false);
        let edit: PendingDocumentEdit = serde_json::from_value(f.ok(json!({
            "path": "知识库/笔记.md", "summary": "一次修改两段",
            "edits": [
                {"startLine": 2, "endLine": 2, "oldText": "第一段", "replacement": "甲\n乙\n丙"},
                {"startLine": 4, "endLine": 4, "oldText": "第三段", "replacement": "末段"},
            ],
        })))
        .unwrap();
        assert_eq!((edit.start_line, edit.end_line), (2, 4));
        assert_eq!(edit.old_text, "第一段\n第二段\n第三段");
        assert_eq!(edit.new_text, "甲\n乙\n丙\n第二段\n末段");
        assert_eq!(f.proposals.load(Ordering::Relaxed), 1);
        assert_eq!(
            document_range::apply_document_edit(DOC, &edit).unwrap(),
            "# 标题\n甲\n乙\n丙\n第二段\n末段"
        );
        assert_eq!(
            std::fs::read_to_string(f.abs("知识库/笔记.md")).unwrap(),
            DOC
        );
    }

    #[test]
    fn any_invalid_batch_item_prevents_the_entire_proposal() {
        let f = fixture("invalid-batch", false);
        for invalid in [
            json!({"startLine": 3, "endLine": 3, "oldText": "错误原文", "replacement": "新段落"}),
            json!({"startLine": 3, "endLine": 3, "replacement": "新段落"}),
            json!({"startLine": 3, "endLine": 3, "oldText": "第二段", "originalHash": "wrong", "replacement": "新段落"}),
            json!({"startLine": 3, "endLine": 3, "oldText": "第二段", "path": "其他文件.md", "replacement": "新段落"}),
        ] {
            f.err(json!({
                "path": "知识库/笔记.md", "edits": [
                    {"startLine": 2, "endLine": 2, "oldText": "第一段", "replacement": "甲"},
                    invalid,
                ],
            }));
        }
        assert_eq!(f.proposals.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn overlapping_empty_or_mixed_batch_parameters_are_refused() {
        let f = fixture("batch-shape", false);
        for args in [
            json!({"edits": []}),
            json!({"edits": {}, "replacement": "x"}),
            json!({"startLine": 1, "edits": [{"startLine": 1, "endLine": 1, "oldText": "# 标题", "replacement": "x"}]}),
            json!({"edits": [
                {"startLine": 2, "endLine": 3, "oldText": "第一段\n第二段", "replacement": "甲"},
                {"startLine": 3, "endLine": 4, "oldText": "第二段\n第三段", "replacement": "乙"},
            ]}),
        ] {
            let mut args = args;
            args["path"] = json!("知识库/笔记.md");
            f.err(args);
        }
        assert_eq!(f.proposals.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn repeated_headings_use_the_explicit_line_numbers_in_a_batch() {
        let content = "# 场景一\n## 词汇\n正文一\n# 场景二\n## 词汇\n正文二";
        let change = prepare_change(content, &ToolArgs::from_value(json!({"edits": [
            {"startLine": 5, "endLine": 5, "oldText": "## 词汇", "replacement": "### 第二组词汇"},
            {"startLine": 2, "endLine": 2, "oldText": "## 词汇", "replacement": "### 第一组词汇\n补充"},
        ]})))
        .unwrap();
        assert_eq!(
            change.new_text,
            "### 第一组词汇\n补充\n正文一\n# 场景二\n### 第二组词汇"
        );
    }

    #[test]
    fn thirty_seven_heading_changes_share_one_document_snapshot() {
        let mut lines = vec!["文档标题".to_owned()];
        let mut edits = vec![json!({
            "startLine": 1, "endLine": 1, "oldText": "文档标题", "replacement": "# 文档标题",
        })];
        let mut vocabulary = Vec::new();
        let mut phrases = Vec::new();
        for scene in 1..=12 {
            let start = lines.len() + 1;
            let title = format!("# 场景 {scene:02}");
            lines.extend([
                title.clone(),
                "## 重点词汇与表达".into(),
                "## 可套用句型".into(),
            ]);
            edits.push(json!({
                "startLine": start, "endLine": start, "oldText": title,
                "replacement": format!("## 场景 {scene:02}"),
            }));
            vocabulary.push(json!({
                "startLine": start + 1, "endLine": start + 1,
                "oldText": "## 重点词汇与表达", "replacement": "### 重点词汇与表达",
            }));
            phrases.push(json!({
                "startLine": start + 2, "endLine": start + 2,
                "oldText": "## 可套用句型", "replacement": "### 可套用句型",
            }));
        }
        edits.extend(vocabulary);
        edits.extend(phrases);
        assert_eq!(edits.len(), 37);
        let change = prepare_change(
            &lines.join("\n"),
            &ToolArgs::from_value(json!({"edits": edits})),
        )
        .unwrap();
        assert_eq!((change.start_line, change.end_line), (1, 37));
        let result = change.new_text.lines().collect::<Vec<_>>();
        assert_eq!(result[0], "# 文档标题");
        for scene in 1..=12 {
            let start = 1 + (scene - 1) * 3;
            assert_eq!(result[start], format!("## 场景 {scene:02}"));
            assert_eq!(result[start + 1], "### 重点词汇与表达");
            assert_eq!(result[start + 2], "### 可套用句型");
        }
    }

    /// 只读目录下连改动建议都不该出现在用户面前。
    #[test]
    fn read_only_folders_refuse_even_a_proposal() {
        let f = fixture("readonly", false);
        f.registry
            .permissions()
            .set_folder_permission(&f.abs("知识库"), AiPermissionLevel::ReadOnly)
            .unwrap();
        assert!(f
            .err(
                json!({ "path": "知识库/笔记.md", "startLine": 1, "endLine": 1,
                         "replacement": "x", "summary": "s" })
            )
            .contains("只读"));
    }

    #[test]
    fn a_missing_file_fails_clearly() {
        let f = fixture("missing", false);
        assert!(f
            .err(
                json!({ "path": "知识库/不存在.md", "startLine": 1, "endLine": 1,
                         "replacement": "x", "summary": "s" })
            )
            .contains("读取文档失败"));
    }

    #[test]
    fn exact_replacements_patch_102_asset_links_and_preserve_every_other_byte() {
        let f = fixture("exact-102-links", false);
        let mut source = String::from("# 资源\r\n");
        for index in 0..102 {
            source.push_str(&format!("[图片 {index}](./assets/image-{index:03}.png)"));
            source.push_str(match index % 3 {
                0 => "\r\n",
                1 => "\n",
                _ => "\r",
            });
        }
        source.push_str("末尾无换行");
        std::fs::write(f.abs("知识库/笔记.md"), &source).unwrap();
        let original_hash = document_range::hash_text(&document_range::normalize_text(&source));
        let edit: PendingDocumentEdit = serde_json::from_value(f.ok(json!({
            "path": "知识库/笔记.md",
            "summary": "转换图片链接",
            "originalHash": original_hash,
            "replacements": [{
                "oldText": "](./assets/",
                "replacement": "](inkcove://open?path=assets%2F",
                "expectedOccurrences": 102
            }]
        })))
        .unwrap();
        assert!(edit.preserve_replacement_endings);
        assert_eq!(edit.exact_replacements.len(), 1);
        let expected = source.replace("](./assets/", "](inkcove://open?path=assets%2F");
        let applied = document_range::apply_document_edit(&source, &edit).unwrap();
        assert_eq!(applied, expected);
        assert_eq!(
            applied.matches("](inkcove://open?path=assets%2F").count(),
            102
        );
        assert!(applied.ends_with("末尾无换行"));
        assert!(!applied.ends_with('\n'));
        assert_eq!(
            std::fs::read_to_string(f.abs("知识库/笔记.md")).unwrap(),
            source
        );
    }

    #[test]
    fn exact_replacements_reject_stale_hash_mismatched_counts_and_overlaps() {
        let f = fixture("exact-invalid", false);
        let correct_hash = document_range::hash_text(&document_range::normalize_text(DOC));
        for (args, expected_error) in [
            (
                json!({"path":"知识库/笔记.md", "replacements":[{"oldText":"第一段","replacement":"甲"}]}),
                "必须提供全文 originalHash",
            ),
            (
                json!({"path":"知识库/笔记.md", "originalHash":"stale", "replacements":[{"oldText":"第一段","replacement":"甲"}]}),
                "已过期或不匹配",
            ),
            (
                json!({"path":"知识库/笔记.md", "originalHash":correct_hash, "replacements":[{"oldText":"段","replacement":"节","expectedOccurrences":2}]}),
                "期望匹配 2 次",
            ),
            (
                json!({"path":"知识库/笔记.md", "originalHash":correct_hash, "replacements":[
                    {"oldText":"第一段","replacement":"甲"},
                    {"oldText":"一段","replacement":"乙"}
                ]}),
                "相互重叠",
            ),
        ] {
            let error = f.err(args);
            assert!(error.contains(expected_error), "{error}");
        }
        assert_eq!(f.proposals.load(Ordering::Relaxed), 0);
        assert_eq!(
            std::fs::read_to_string(f.abs("知识库/笔记.md")).unwrap(),
            DOC
        );
    }

    #[test]
    fn range_edit_accepts_hash_only_but_rejects_missing_proof() {
        let f = fixture("hash-only-range", false);
        let error = f.err(json!({
            "path":"知识库/笔记.md", "startLine":2, "endLine":2, "replacement":"甲"
        }));
        assert!(error.contains("oldText 或 originalHash"), "{error}");
        let edit: PendingDocumentEdit = serde_json::from_value(f.ok(json!({
            "path":"知识库/笔记.md", "startLine":2, "endLine":2,
            "originalHash":document_range::hash_text("第一段"), "replacement":"甲"
        })))
        .unwrap();
        assert_eq!(edit.old_text, "第一段");
        assert_eq!(edit.new_text, "甲");
        assert!(!edit.preserve_replacement_endings);
    }
}
