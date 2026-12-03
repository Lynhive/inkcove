//! 从 `assets/tool-definitions.json` 加载工具定义，过滤已停用的工具，并补充原生工具。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::super::models::AiToolDefinition;

const RAW: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/tool-definitions.json"
));
const CANVAS_RAW: &str = r#"[
 {"type":"function","function":{"name":"canvas_get","description":"读取 .mcanvas 画布的文字、笔迹、卡片、内容 revision 和建议绘图区域。画画或写字前先读取，再使用 canvas_draw 直接绘制。path 省略时使用本轮用户打开的画布。","parameters":{"type":"object","properties":{"path":{"type":"string","description":"画布路径，可省略"}},"additionalProperties":false}}},
 {"type":"function","function":{"name":"canvas_add_cards","description":"向已有画布添加文档、Base 记录、日程或 PDF 批注的 Inkcove 对象 URL。会校验引用和画布格式后保存。","parameters":{"type":"object","properties":{"path":{"type":"string"},"references":{"type":"array","items":{"type":"string"},"minItems":1}},"required":["path","references"],"additionalProperties":false}}},
 {"type":"function","function":{"name":"canvas_move_card","description":"移动画布中的一个卡片到指定坐标。","parameters":{"type":"object","properties":{"path":{"type":"string"},"cardId":{"type":"string"},"x":{"type":"number"},"y":{"type":"number"}},"required":["path","cardId","x","y"],"additionalProperties":false}}}
]"#;
const RETIRED_INLINE_BLOCK_TOOLS: &[&str] = &[
    "document_blocks_list",
    "document_block_read",
    "document_block_propose_edit",
];

static ALL: LazyLock<Vec<AiToolDefinition>> = LazyLock::new(|| {
    let mut tools = serde_json::from_str::<Vec<AiToolDefinition>>(RAW)
        .expect("内置工具定义 JSON 损坏——assets/tool-definitions.json 需重新生成")
        .into_iter()
        // 生成的资源中保留旧的数据结构，是为了兼容较早的安装版本；
        // Inkcove 现行的工具目录和 Agent 可选能力里绝不含它们。
        .filter(|tool| !RETIRED_INLINE_BLOCK_TOOLS.contains(&tool.function.name.as_str()))
        .collect::<Vec<_>>();
    // Native search now accepts the shared query grammar; keep the generated
    // tool schema intact while advertising the runtime capability to agents.
    if let Some(tool) = tools
        .iter_mut()
        .find(|tool| tool.function.name == "content_search")
    {
        tool.function.description.push_str(" 支持结构化查询：file:、path:、tag:、[属性:值]、task:、task-todo:、task-done:、line:(条件)、paragraph:(条件)，以及 OR、-排除、括号和隐式 AND。");
        if let Some(query) = tool
            .function
            .parameters
            .get_mut("properties")
            .and_then(|properties| properties.get_mut("query"))
        {
            query["description"] = serde_json::json!("文本或结构化查询，例如 path:课程 [状态:待复习]；比较示例 [进度>=50]。语法错误会返回错误提示。");
        }
    }
    tools.extend(
        serde_json::from_str::<Vec<AiToolDefinition>>(CANVAS_RAW).expect("内置画布工具定义损坏"),
    );
    tools.extend(
        serde_json::from_str::<Vec<AiToolDefinition>>(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/canvas-drawing-tools.json"
        )))
        .expect("内置绘图工具定义损坏"),
    );
    tools.extend(
        serde_json::from_str::<Vec<AiToolDefinition>>(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/base-automation-tools.json"
        )))
        .expect("自动化工具定义损坏"),
    );
    tools.extend(
        serde_json::from_str::<Vec<AiToolDefinition>>(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/script-tools.json"
        )))
        .expect("脚本工具定义损坏"),
    );
    tools.push(super::image_inspect_tool::definition());
    tools.extend(super::workflow_tools::definitions());
    tools.extend(super::desktop_tools::definitions());
    tools.extend(super::skill_tools::definitions());
    tools.extend(super::temporary_document_tools::definitions());
    tools.extend(super::document_backup_tools::definitions());
    tools.extend(super::console_tools::definitions());
    for tool in tools.iter_mut().filter(|tool| {
        matches!(
            tool.function.name.as_str(),
            "agenda_batch" | "agenda_plan_day"
        )
    }) {
        tool.function.description.push('\n');
        tool.function
            .description
            .push_str(super::agenda_tools::INTENT_TOOL_NOTE);
        tool.function.description.push('\n');
        tool.function
            .description
            .push_str(super::agenda_tools::DAILY_LIFE_TOOL_NOTE);
    }
    tools
});

/// 全部内置工具定义。顺序与旧版一致，模型看到的顺序会影响选择倾向。
pub fn all() -> &'static [AiToolDefinition] {
    &ALL
}

pub fn count() -> usize {
    ALL.len()
}

pub fn find(name: &str) -> Option<&'static AiToolDefinition> {
    let name = canonical_name(name);
    ALL.iter().find(|t| t.function.name == name)
}

pub fn canonical_name(name: &str) -> &str {
    match name {
        "mochi_docs" => "inkcove_docs",
        other => other,
    }
}

pub fn names() -> Vec<&'static str> {
    ALL.iter().map(|t| t.function.name.as_str()).collect()
}

/// 按 Agent 的工具选择过滤，并套用用户在 `Tools/<name>/TOOL.md` 里改写的描述。
///
/// 选择清单中的未知工具名会被静默忽略，防止用户编辑 Agent 文档时
/// 因单个名称拼写错误导致整组工具失效。
pub fn resolve(
    selection: &super::super::agent_config::Selection,
    overrides: &BTreeMap<String, String>,
) -> Vec<AiToolDefinition> {
    ALL.iter()
        .filter(|t| selection.contains(&t.function.name))
        .map(|t| {
            let mut tool = t.clone();
            if let Some(desc) = overrides.get(&tool.function.name) {
                tool.function.description = desc.clone();
                if matches!(
                    tool.function.name.as_str(),
                    "file_read"
                        | "current_document_get"
                        | "document_range_propose_edit"
                        | "script_environment"
                        | "script_run"
                        | "shell_run"
                        | "plugins_manage"
                ) && desc != &t.function.description
                {
                    tool.function.description.push_str("\n当前安装版工具契约：");
                    tool.function.description.push_str(&t.function.description);
                }
            }
            if matches!(
                tool.function.name.as_str(),
                "agenda_batch" | "agenda_plan_day"
            ) && !tool
                .function
                .description
                .contains(super::agenda_tools::INTENT_TOOL_NOTE)
            {
                tool.function
                    .description
                    .push_str("\n当前安装版意图澄清规则：");
                tool.function
                    .description
                    .push_str(super::agenda_tools::INTENT_TOOL_NOTE);
            }
            if matches!(
                tool.function.name.as_str(),
                "agenda_batch" | "agenda_plan_day"
            ) && !tool
                .function
                .description
                .contains(super::agenda_tools::DAILY_LIFE_TOOL_NOTE)
            {
                tool.function.description.push('\n');
                tool.function
                    .description
                    .push_str(super::agenda_tools::DAILY_LIFE_TOOL_NOTE);
            }
            tool
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::agent_config::Selection;

    #[test]
    fn daily_life_contract_survives_custom_tool_descriptions() {
        let names = vec!["agenda_batch".to_owned(), "agenda_plan_day".to_owned()];
        let selection = Selection::List(names.clone());
        let overrides = names
            .iter()
            .map(|name| (name.clone(), "我的工具说明".to_owned()))
            .collect();
        for tool in resolve(&selection, &overrides) {
            assert!(tool.function.description.starts_with("我的工具说明"));
            assert_eq!(
                tool.function
                    .description
                    .matches(super::super::agenda_tools::DAILY_LIFE_TOOL_NOTE)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn embedded_definitions_parse() {
        assert_eq!(
            count(),
            84 + crate::ai::tools::console_tools::SPECS.len()
                + crate::ai::tools::temporary_document_tools::definitions().len()
                + crate::ai::tools::document_backup_tools::definitions().len(),
            "内置工具目录数量与预期不符"
        );
        // 重名的工具会被先注册的同名定义遮住，模型永远调用不到。
        let mut names: Vec<&str> = ALL.iter().map(|t| t.function.name.as_str()).collect();
        let total = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), total, "工具名称重复");
        assert!(total > 0);
        assert!(ALL.iter().all(|t| t.kind == "function"));
        assert!(ALL.iter().all(|t| !t.function.name.is_empty()));
        assert!(ALL.iter().all(|t| !t.function.description.is_empty()));
    }

    #[test]
    fn every_tool_has_an_object_schema() {
        for tool in all() {
            let p = &tool.function.parameters;
            assert_eq!(
                p.get("type").and_then(|v| v.as_str()),
                Some("object"),
                "{} 的 parameters 不是 object",
                tool.function.name
            );
            assert!(
                p.get("properties").is_some(),
                "{} 缺 properties",
                tool.function.name
            );
        }
    }

    #[test]
    fn names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for name in names() {
            assert!(seen.insert(name), "工具名重复: {name}");
        }
    }

    #[test]
    fn registers_workspace_document_and_agenda_tools() {
        for name in [
            "git_commit",
            "git_history",
            "git_file_diff",
            "git_restore_file",
            "document_export",
            "image_inspect",
            "document_range_propose_edit",
            "document_backup_list",
            "document_backup_restore",
            "path_rename",
            "file_delete",
            "folder_delete",
            "kb_create",
            "kb_select",
            "agenda_overview",
            "agenda_list",
            "agenda_get",
            "agenda_find_free_time",
            "agenda_history",
            "agenda_batch",
            "agenda_plan_day",
            "agenda_apply_change",
            "agent_plan",
            "inkcove_docs",
            "shell_run",
            "settings_reset",
            "settings_open_ui",
        ] {
            assert!(find(name).is_some(), "缺工具 {name}");
        }
    }

    #[test]
    fn omits_unsupported_schedule_delete() {
        assert!(
            find("schedule_delete").is_none(),
            "工具目录不提供 schedule_delete"
        );
    }

    #[test]
    fn resolve_filters_by_selection() {
        let picked = resolve(
            &Selection::List(vec!["file_read".into(), "不存在的工具".into()]),
            &BTreeMap::new(),
        );
        assert_eq!(picked.len(), 1, "未知工具名应被忽略而不是报错");
        assert_eq!(picked[0].function.name, "file_read");

        assert_eq!(resolve(&Selection::All, &BTreeMap::new()).len(), count());
    }

    #[test]
    fn resolve_applies_description_overrides() {
        let mut overrides = BTreeMap::new();
        overrides.insert("folder_list".to_string(), "用户改写过的说明".to_string());
        let picked = resolve(&Selection::List(vec!["folder_list".into()]), &overrides);
        assert_eq!(picked[0].function.description, "用户改写过的说明");
        // 未被覆盖的保持原样
        let untouched = resolve(&Selection::List(vec!["file_write".into()]), &overrides);
        assert_ne!(untouched[0].function.description, "用户改写过的说明");
    }

    #[test]
    fn legacy_range_description_retains_current_batch_and_execution_contract() {
        let legacy = "用户原有说明：此工具只返回待确认 diff，不直接写文件。";
        let tools = resolve(
            &Selection::List(vec!["document_range_propose_edit".into()]),
            &BTreeMap::from([("document_range_propose_edit".into(), legacy.into())]),
        );
        let tool = &tools[0].function;
        assert!(tool.description.starts_with(legacy));
        assert!(tool.description.contains("status=applied"));
        assert!(tool.description.contains("edits"));
        assert!(tool.description.contains("hash-only"));
        assert!(tool.description.contains("oldText") && tool.description.contains("originalHash"));
        assert!(tool.description.contains("replacements"));
        assert_eq!(tool.parameters["properties"]["edits"]["maxItems"], 128);
        assert!(tool.parameters["properties"]["edits"]["items"]["required"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("replacement")));
        assert!(tool.parameters["properties"]["edits"]["items"]["anyOf"]
            .as_array()
            .is_some());
    }

    #[test]
    fn legacy_document_read_descriptions_keep_range_and_hash_contracts() {
        for name in ["file_read", "current_document_get"] {
            let legacy = "读取文档正文。";
            let tools = resolve(
                &Selection::List(vec![name.into()]),
                &BTreeMap::from([(name.into(), legacy.into())]),
            );
            let tool = &tools[0].function;
            assert!(tool.description.starts_with(legacy));
            for field in ["startLine", "endLine", "includeLineNumbers"] {
                assert!(
                    tool.parameters["properties"].get(field).is_some(),
                    "{name}: {field}"
                );
            }
            assert!(tool.description.contains("totalLines"));
            assert!(tool.description.contains("originalHash"));
            assert!(tool.description.contains("oldText 复制 content"));
        }
    }

    #[test]
    fn legacy_script_descriptions_keep_the_current_runtime_contract() {
        let legacy = "原有描述：只能使用内置 Python，缺失时停止。";
        for name in ["script_environment", "script_run"] {
            let tools = resolve(
                &Selection::List(vec![name.into()]),
                &BTreeMap::from([(name.into(), legacy.into())]),
            );
            let description = &tools[0].function.description;
            assert!(description.starts_with(legacy));
            assert!(description.contains("当前安装版工具契约"));
            assert!(description.contains("python/python3"));
            assert!(description.contains("PowerShell 或 CMD"));
        }
    }

    #[test]
    fn legacy_command_descriptions_get_current_automatic_execution_contract() {
        for name in ["script_run", "shell_run"] {
            let legacy = "旧版说明：每次调用都必须先审批。";
            let tools = resolve(
                &Selection::List(vec![name.into()]),
                &BTreeMap::from([(name.into(), legacy.into())]),
            );
            let description = &tools[0].function.description;
            assert!(description.starts_with(legacy));
            assert!(description.contains("当前安装版工具契约"));
            assert!(description.contains("自动执行模式"));
            assert!(description.contains("返回结果"));
        }
    }

    #[test]
    fn legacy_plugin_description_retains_current_authoring_contract() {
        let legacy = "查询、安装、启用、停用、卸载和打包原生插件。参数按对应 Skill 的操作契约提供；变更后回读。";
        let tools = resolve(
            &Selection::List(vec!["plugins_manage".into()]),
            &BTreeMap::from([("plugins_manage".into(), legacy.into())]),
        );
        let tool = &tools[0].function;
        assert!(tool.description.starts_with(legacy));
        assert!(tool.description.contains("当前安装版工具契约"));
        assert!(tool
            .description
            .contains(&find("plugins_manage").unwrap().function.description));
        for action in ["guide", "scaffold", "test"] {
            assert!(tool.parameters["properties"]["action"]["enum"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!(action)));
        }
        assert!(tool.description.contains("guide"));
        assert!(tool.description.contains("scaffold"));
        assert!(tool.description.contains("test"));
    }
}
