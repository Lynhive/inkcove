//! 每轮重新校验当前工具上限与权限；对话历史中的成功 Skill load 仅恢复披露。
use super::{ToolArgs, ToolExecutor, ToolOutcome};
use crate::ai::{
    agent_config::SkillDefinition,
    models::{AiMessage, AiToolDefinition},
    permission::AiToolAction,
};
use serde_json::json;
use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, Mutex},
};

pub const INITIAL: &[&str] = &[
    "workspace_get_state",
    "current_document_get",
    "image_inspect",
    "agent_plan",
    "skill_list",
    "skill_load",
    "temporary_document_write",
    "temporary_document_read",
];

/// 从本对话的工具往返中取出成功加载过的 Skill。调用 ID 必须对应一条
/// `skill_load` 调用，且回执必须是成功的本地工具结果；恢复阶段仍会重新校验
/// Skill 是否存在以及它的工具是否属于当前 Agent 的 eligible 集合。
pub fn loaded_skill_ids(messages: &[AiMessage]) -> Vec<String> {
    let mut pending = HashSet::new();
    let mut loaded = Vec::new();

    for message in messages {
        if message.role == "assistant" {
            if let Some(calls) = &message.tool_calls {
                pending.extend(
                    calls
                        .iter()
                        .filter(|call| call.function.name == "skill_load")
                        .map(|call| call.id.clone()),
                );
            }
            continue;
        }

        if message.role != "tool" || message.name.as_deref() != Some("skill_load") {
            continue;
        }
        let Some(call_id) = message.tool_call_id.as_deref() else {
            continue;
        };
        if !pending.remove(call_id) {
            continue;
        }
        let Some(result) = message
            .content
            .as_deref()
            .and_then(|content| serde_json::from_str::<serde_json::Value>(content).ok())
        else {
            continue;
        };
        if result.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
            continue;
        }
        let Some(id) = result
            .get("data")
            .and_then(|data| data.get("id").or_else(|| data.get("name")))
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.trim().is_empty())
        else {
            continue;
        };
        if !loaded.iter().any(|existing| existing == id) {
            loaded.push(id.to_owned());
        }
    }

    loaded
}

pub struct SkillSession {
    pub skills: Vec<SkillDefinition>,
    eligible: Option<Vec<AiToolDefinition>>,
    active: HashSet<String>,
    pub loaded: Vec<String>,
}
impl SkillSession {
    pub fn new(skills: Vec<SkillDefinition>) -> Self {
        Self {
            skills,
            eligible: None,
            active: HashSet::new(),
            loaded: vec![],
        }
    }
    pub fn enable(&mut self, eligible: Vec<AiToolDefinition>) {
        self.active = INITIAL.iter().map(|s| (*s).into()).collect();
        self.loaded.clear();
        let external = eligible
            .iter()
            .filter(|t| super::definitions::find(&t.function.name).is_none())
            .map(|t| t.function.name.clone())
            .collect::<Vec<_>>();
        if !external.is_empty() {
            self.skills.push(SkillDefinition { id: "外部服务".into(), name: "外部服务".into(), description: Some("调用当前已连接的外部 MCP 服务".into()), aliases: vec![], tools: external, mcps: vec![], body: "只使用当前已连接并允许的服务。按照工具参数契约操作；工具成功前不要声称已经完成。".into(), source_path: String::new() });
        }
        self.eligible = Some(eligible);
    }
    pub fn definitions(&self) -> Option<Vec<AiToolDefinition>> {
        self.eligible.as_ref().map(|all| {
            all.iter()
                .filter(|t| self.active.contains(&t.function.name))
                .cloned()
                .collect()
        })
    }

    pub fn allows(&self, name: &str) -> bool {
        self.eligible.is_none() || self.active.contains(name)
    }
    fn load(&mut self, args: &ToolArgs) -> ToolOutcome {
        let id = args.str_required("id")?;
        let skill = self
            .skills
            .iter()
            .find(|s| s.id == id || s.name == id || s.aliases.iter().any(|a| a == id))
            .ok_or("找不到 Skill，请先调用 skill_list")?;
        // References follow this run's eligible capabilities, rather than the
        // workspace Skill's expanded catalog. Otherwise a read-only run can
        // receive a write-interface upgrade notice for unavailable tools.
        let tools = skill
            .tools
            .iter()
            .map(|name| super::definitions::canonical_name(name).to_owned())
            .filter(|name| {
                self.eligible
                    .as_ref()
                    .is_none_or(|all| all.iter().any(|t| &t.function.name == name))
            })
            .collect::<Vec<_>>();
        let compiled = crate::ai::agent_config::skill_catalog::console_reference(&tools);
        let mut body = if args.str_opt("reference") == Some("console-api.md") && compiled.is_some()
        {
            compiled.clone().unwrap()
        } else if let Some(reference) = args.str_opt("reference") {
            let relative = Path::new(reference);
            if relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("reference 必须是 Skill 目录内的相对路径".into());
            }
            let root = Path::new(&skill.source_path)
                .parent()
                .ok_or("此 Skill 没有参考文件")?
                .canonicalize()
                .map_err(|e| e.to_string())?;
            let path = root
                .join(relative)
                .canonicalize()
                .map_err(|e| e.to_string())?;
            if !path.starts_with(&root) {
                return Err("reference 不得越出 Skill 目录".into());
            }
            if path.metadata().map_err(|e| e.to_string())?.len() > 128 * 1024 {
                return Err("参考文件超过 128 KiB，请拆分后加载".into());
            }
            std::fs::read_to_string(path).map_err(|e| e.to_string())?
        } else {
            let mut body = skill.body.clone();
            if compiled.is_some() {
                body.push_str("\n\n控制台扩展：当前允许的工具有随包参数参考。需要细节时继续调用 skill_load，使用同一 id 和 reference: console-api.md 按需读取；参考只覆盖本轮实际可用工具，不增加任何权限或启用不可用写操作。");
            }
            body
        };
        let unavailable = skill
            .tools
            .iter()
            .filter(|name| !tools.contains(name))
            .cloned()
            .collect::<Vec<_>>();
        // 工作区中的旧 Skill 只介绍生成文件，容易把“对话里展示”误导为写文件。
        // 展示不依赖写权限；当前渲染开关仍由系统提示决定。
        if skill.id == "互动演示" && !body.contains(crate::ai::rich_response::INLINE_DEMO_GUIDANCE)
        {
            body.push_str("\n\n");
            body.push_str(crate::ai::rich_response::INLINE_DEMO_GUIDANCE);
        }
        if (skill.id == "互动演示"
            || tools
                .iter()
                .any(|name| name == "document_range_propose_edit"))
            && !body.contains(crate::ai::rich_response::DOCUMENT_DEMO_GUIDANCE)
        {
            body.push_str("\n\n");
            body.push_str(crate::ai::rich_response::DOCUMENT_DEMO_GUIDANCE);
        }
        // 已安装工作区可能仍保留旧版“永远只提案”的说明。此处追加当前工具契约说明，
        // 在不覆盖用户 Skill 文件的前提下避免旧描述阻断自动执行与批量编辑。
        if tools
            .iter()
            .any(|name| name == "document_range_propose_edit")
        {
            body.push_str("\n\n以下为当前安装版本的文档工具契约：\n");
            body.push_str(crate::ai::agent_config::skill_catalog::DOCUMENT_EDIT_GUIDANCE);
        }
        if tools
            .iter()
            .any(|name| matches!(name.as_str(), "script_environment" | "script_run"))
            && !body.contains(crate::script::GUIDE)
        {
            body.push_str("\n\n以下为当前安装版本的脚本工具契约；早期禁止使用系统 Python 的环境说明已过时，“脚本始终逐次审批”也已改为遵循当前执行模式。环境和审批状态以 script_environment 与执行工具的实际回执为准：\n");
            body.push_str(crate::script::GUIDE);
        }
        if tools
            .iter()
            .any(|name| matches!(name.as_str(), "agenda_batch" | "agenda_plan_day"))
            && !body.contains(super::agenda_tools::INTENT_GUIDANCE)
        {
            body = format!(
                "当前日程工具契约以本轮可用的 `agenda_*` 工具定义为准。旧版 `schedule_*` 调用示例已过时。\n\n{}\n\n{body}",
                super::agenda_tools::INTENT_GUIDANCE
            );
        }
        if tools.iter().any(|name| {
            matches!(
                name.as_str(),
                "agenda_report_context"
                    | "agenda_report_create"
                    | "agenda_document_links"
                    | "activity_range"
            )
        }) && !body.contains(super::agenda_document_tools::GUIDE)
        {
            body.push_str(
                "\n\n以下为当前安装版本的日程活动、报告输出与授权关联规则（保留原有格式偏好）：\n",
            );
            body.push_str(super::agenda_document_tools::GUIDE);
        }
        if skill.id == "插件创作"
            && !body.contains(crate::ai::agent_config::skill_catalog::PLUGIN_GUIDE)
        {
            body = format!(
                "{}\n\n## 工作区约定与参考\n保留用户指定的清单格式和团队约定；宿主能力以 guide 回执为准，以下历史说明不改变实际工具与权限。\n\n{}",
                crate::ai::agent_config::skill_catalog::PLUGIN_GUIDE,
                body
            );
        }
        self.active.extend(tools.iter().cloned());
        if !self.loaded.contains(&skill.name) {
            self.loaded.push(skill.name.clone());
        }
        Ok(
            json!({"id":skill.id,"name":skill.name,"instructions":body,"tools":tools,"unavailableTools":unavailable,"note":"工具将在下一次模型请求中提供；原有权限、路径范围和审批要求仍然有效。"}),
        )
    }
}

pub struct SkillToolExecutor(pub Arc<Mutex<SkillSession>>);
impl ToolExecutor for SkillToolExecutor {
    fn handles(&self, name: &str) -> bool {
        matches!(name, "skill_list" | "skill_load")
    }
    fn required_actions(&self, name: &str, args: &ToolArgs) -> Vec<(AiToolAction, Option<String>)> {
        let path = if name == "skill_load" {
            self.0
                .lock()
                .ok()
                .and_then(|s| {
                    s.skills
                        .iter()
                        .find(|s| {
                            Some(s.id.as_str()) == args.str_opt("id")
                                || Some(s.name.as_str()) == args.str_opt("id")
                                || s.aliases
                                    .iter()
                                    .any(|a| Some(a.as_str()) == args.str_opt("id"))
                        })
                        .map(|s| {
                            args.str_opt("reference")
                                .and_then(|r| {
                                    Path::new(&s.source_path)
                                        .parent()
                                        .map(|p| p.join(r).to_string_lossy().into_owned())
                                })
                                .unwrap_or_else(|| s.source_path.clone())
                        })
                })
                .filter(|p| !p.is_empty())
        } else {
            None
        };
        vec![(AiToolAction::ReadFile, path)]
    }
    fn call(&self, name: &str, args: &ToolArgs) -> ToolOutcome {
        let mut session = self.0.lock().map_err(|_| "Skill 会话不可用")?;
        match name {
            "skill_list" => {
                let query = args.str_opt("query").unwrap_or("").to_lowercase();
                Ok(
                    json!({"skills":session.skills.iter().filter(|s| format!("{} {} {}",s.name,s.description.as_deref().unwrap_or(""),s.aliases.join(" ")).to_lowercase().contains(&query)).map(|s| json!({"id":s.id,"name":s.name,"description":s.description})).collect::<Vec<_>>()}),
                )
            }
            "skill_load" => session.load(args),
            _ => Err("未知 Skill 工具".into()),
        }
    }
}

pub fn definitions() -> Vec<AiToolDefinition> {
    serde_json::from_value(json!([
        {"type":"function","function":{"name":"skill_list","description":"查询可用能力目录，仅返回 Skill 名称和用途；需要时再用 skill_load 加载。","parameters":{"type":"object","properties":{"query":{"type":"string"}},"additionalProperties":false}}},
        {"type":"function","function":{"name":"skill_load","description":"按 ID 加载 Skill 的操作指引，并在下一轮提供该能力的工具。可按需读取正文引用的参考文件。","parameters":{"type":"object","properties":{"id":{"type":"string"},"reference":{"type":"string","description":"可选，Skill 目录内的参考文件相对路径"}},"required":["id"],"additionalProperties":false}}}
    ])).expect("Skill schemas")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_interactive_skill_supports_inline_replies_without_write_tools() {
        let legacy = "生成一个 .html 文件，用 file_write 写入工作区，再给出文件链接。";
        let mut skill = crate::ai::agent_config::skill_catalog::bundled_skills()
            .into_iter()
            .find(|skill| skill.id == "互动演示")
            .unwrap();
        skill.body = legacy.into();
        let mut session = SkillSession::new(vec![skill]);
        session.enable(vec![]);
        for _ in 0..2 {
            let result = session
                .load(&ToolArgs::from_value(json!({"id":"互动演示"})))
                .unwrap();
            let body = result["instructions"].as_str().unwrap();
            assert!(body.starts_with(legacy));
            assert_eq!(
                body.matches(crate::ai::rich_response::INLINE_DEMO_GUIDANCE)
                    .count(),
                1
            );
            assert!(body.contains("mochi-widget"));
            assert!(body.contains("```html"));
            assert!(body.contains(crate::ai::rich_response::DOCUMENT_DEMO_GUIDANCE));
            assert!(result["tools"].as_array().unwrap().is_empty());
            assert!(!session.allows("file_write"));
            assert_eq!(session.skills[0].body, legacy);
        }
    }

    #[test]
    fn customized_daily_skill_keeps_body_and_gets_current_report_contract() {
        let mut skill = crate::ai::agent_config::skill_catalog::bundled_skills()
            .into_iter()
            .find(|skill| skill.id == "日报格式")
            .unwrap();
        skill.body = "用户的自定义日报格式：保留两段式。".into();
        let mut session = SkillSession::new(vec![skill]);
        session.enable(vec![super::super::definitions::find(
            "agenda_report_context",
        )
        .unwrap()
        .clone()]);
        let result = session
            .load(&ToolArgs::from_value(json!({"id":"日报格式"})))
            .unwrap();
        let body = result["instructions"].as_str().unwrap();
        assert!(body.starts_with("用户的自定义日报格式"));
        assert!(body.contains("打开不算"));
        assert!(body.contains("等待授权后加载"));
        assert_eq!(session.skills[0].body, "用户的自定义日报格式：保留两段式。");
    }

    #[test]
    fn legacy_script_skill_gets_runtime_fallback_without_changing_saved_instructions() {
        let legacy =
            "原有脚本规范：缺失环境时报告错误，不擅自安装或退回系统 Python。脚本始终逐次审批。";
        let mut skill = crate::ai::agent_config::skill_catalog::bundled_skills()
            .into_iter()
            .find(|skill| skill.id == "脚本执行")
            .unwrap();
        skill.body = legacy.into();
        let mut session = SkillSession::new(vec![skill.clone()]);
        session.enable(vec![super::super::definitions::find("script_environment")
            .unwrap()
            .clone()]);
        let loaded = session
            .load(&ToolArgs::from_value(json!({"id":"脚本执行"})))
            .unwrap();
        let instructions = loaded["instructions"].as_str().unwrap();
        assert!(instructions.starts_with(legacy));
        assert!(instructions.contains("环境说明已过时"));
        assert!(instructions.contains("python") && instructions.contains("python3"));
        assert!(instructions.contains("recommendedLanguage"));
        assert!(instructions.contains("自动执行模式直接运行并返回真实结果"));
        assert!(instructions.contains("也已改为遵循当前执行模式"));
        assert!(instructions.contains("不能把 Python 源码交给 PowerShell/CMD 执行"));
        assert_eq!(session.skills[0].body, legacy);

        let mut unavailable = SkillSession::new(vec![skill]);
        unavailable.enable(vec![]);
        let loaded = unavailable
            .load(&ToolArgs::from_value(json!({"id":"脚本执行"})))
            .unwrap();
        assert_eq!(loaded["instructions"], legacy);
        assert!(!unavailable.allows("script_environment"));
    }

    #[test]
    fn legacy_document_skill_gets_current_contract_only_when_tool_is_available() {
        let legacy = "用户保留的编辑规范；旧版只生成待批准提案。";
        let mut skill = crate::ai::agent_config::skill_catalog::bundled_skills()
            .into_iter()
            .find(|skill| skill.id == "文档编辑")
            .unwrap();
        skill.body = legacy.into();
        let mut session = SkillSession::new(vec![skill.clone()]);
        session.enable(vec![super::super::definitions::find(
            "document_range_propose_edit",
        )
        .unwrap()
        .clone()]);
        let result = session
            .load(&ToolArgs::from_value(json!({"id":"文档编辑"})))
            .unwrap();
        let instructions = result["instructions"].as_str().unwrap();
        assert!(instructions.starts_with(legacy));
        assert!(instructions.contains("edits 数组"));
        assert!(instructions.contains("oldText"));
        assert!(instructions.contains("applied 才表示已写入"));
        assert_eq!(session.skills[0].body, legacy);

        let mut unavailable = SkillSession::new(vec![skill]);
        unavailable.enable(vec![]);
        let result = unavailable
            .load(&ToolArgs::from_value(json!({"id":"文档编辑"})))
            .unwrap();
        assert!(!result["instructions"]
            .as_str()
            .unwrap()
            .contains("edits 数组"));
        assert!(!unavailable.allows("document_range_propose_edit"));
    }

    #[test]
    fn loaded_skill_ids_only_accept_successful_paired_tool_results() {
        let call = |id: &str| crate::ai::models::AiToolCall {
            id: id.into(),
            kind: "function".into(),
            function: crate::ai::models::AiToolFunction {
                name: "skill_load".into(),
                arguments: "{}".into(),
            },
        };
        let assistant = AiMessage {
            tool_calls: Some(vec![
                call("load-ok"),
                call("load-failed"),
                call("load-again"),
            ]),
            ..AiMessage::new("assistant", "")
        };
        let history = vec![
            assistant,
            AiMessage::tool_result(
                "load-ok",
                "skill_load",
                r#"{"ok":true,"data":{"id":"工作区文件","name":"工作区文件"}}"#,
            ),
            AiMessage::tool_result(
                "load-failed",
                "skill_load",
                r#"{"ok":false,"error":"找不到 Skill"}"#,
            ),
            AiMessage::tool_result(
                "load-again",
                "skill_load",
                r#"{"ok":true,"data":{"id":"工作区文件","name":"工作区文件"}}"#,
            ),
            AiMessage::tool_result(
                "orphan",
                "skill_load",
                r#"{"ok":true,"data":{"id":"插件创作"}}"#,
            ),
        ];
        let ids = loaded_skill_ids(&history);
        assert_eq!(ids, vec!["工作区文件".to_owned()]);
    }

    #[test]
    fn custom_plugin_skill_gets_current_capabilities_before_its_v2_target() {
        let custom =
            "只维护用户指定的 manifestVersion: 2 插件，保留 ID；团队发布前必须检查版本号。";
        let mut skill = crate::ai::agent_config::skill_catalog::bundled_skills()
            .into_iter()
            .find(|skill| skill.id == "插件创作")
            .unwrap();
        skill.body = custom.into();
        for name in &mut skill.tools {
            if name == "inkcove_docs" {
                *name = "mochi_docs".into();
            }
        }
        let mut session = SkillSession::new(vec![skill]);
        session.enable(vec![
            super::super::definitions::find("folder_list")
                .unwrap()
                .clone(),
            super::super::definitions::find("file_read")
                .unwrap()
                .clone(),
            super::super::definitions::find("file_write")
                .unwrap()
                .clone(),
            super::super::definitions::find("inkcove_docs")
                .unwrap()
                .clone(),
            super::super::definitions::find("plugins_manage")
                .unwrap()
                .clone(),
        ]);

        let result = session
            .load(&ToolArgs::from_value(json!({"id":"插件创作"})))
            .unwrap();
        let instructions = result["instructions"].as_str().unwrap();
        assert!(result["tools"]
            .as_array()
            .unwrap()
            .contains(&json!("inkcove_docs")));
        assert!(!result["tools"]
            .as_array()
            .unwrap()
            .contains(&json!("mochi_docs")));
        assert!(instructions.starts_with(crate::ai::agent_config::skill_catalog::PLUGIN_GUIDE));
        assert!(instructions.contains("inkcove.ui.registerView"));
        assert!(instructions.contains("plugins_manage"));
        assert!(instructions.contains("宿主能力以 guide 回执为准"));
        assert!(instructions.contains("保留用户指定的清单格式和团队约定"));
        assert!(
            instructions.find("inkcove.ui.registerView").unwrap()
                < instructions.find(custom).unwrap()
        );
        assert_eq!(instructions.matches(custom).count(), 1);
        assert_eq!(session.skills[0].body, custom);
    }

    #[test]
    fn plugin_capabilities_do_not_depend_on_disclosing_management_tools() {
        let mut skill = crate::ai::agent_config::skill_catalog::bundled_skills()
            .into_iter()
            .find(|skill| skill.id == "插件创作")
            .unwrap();
        skill.body = "保留团队命名规范。".into();
        let mut session = SkillSession::new(vec![skill]);
        session.enable(vec![super::super::definitions::find("file_read")
            .unwrap()
            .clone()]);
        let result = session
            .load(&ToolArgs::from_value(json!({"id":"插件创作"})))
            .unwrap();
        assert!(result["instructions"]
            .as_str()
            .unwrap()
            .contains("inkcove.storage"));
        assert!(!session.allows("plugins_manage"));
        assert_eq!(result["tools"], json!(["file_read"]));
        assert!(result["unavailableTools"]
            .as_array()
            .unwrap()
            .contains(&json!("plugins_manage")));
    }

    #[test]
    fn console_contract_is_disclosed_only_for_the_loaded_module() {
        let mut session =
            SkillSession::new(crate::ai::agent_config::skill_catalog::bundled_skills());
        session.enable(super::super::definitions::all().to_vec());
        assert_eq!(session.definitions().unwrap().len(), INITIAL.len());
        let loaded = session
            .load(&ToolArgs::from_value(json!({"id":"系统管理"})))
            .unwrap();
        assert!(loaded["instructions"]
            .as_str()
            .unwrap()
            .contains("console-api.md"));
        assert!(!loaded["instructions"]
            .as_str()
            .unwrap()
            .contains("## sync_manage"));
        assert!(session.allows("sync_manage"));
        assert!(!session.allows("exam_manage"));
        let detail = session
            .load(&ToolArgs::from_value(
                json!({"id":"系统管理","reference":"console-api.md"}),
            ))
            .unwrap();
        let body = detail["instructions"].as_str().unwrap();
        assert!(body.contains("## sync_manage"));
        assert!(!body.contains("## exam_manage"));
    }
    #[test]
    fn references_are_loaded_separately_and_cannot_escape_skill_directory() {
        let root = crate::test_support::TempWorkspace::new("mochi-skill-ref-");
        std::fs::create_dir_all(root.join("references")).unwrap();
        std::fs::write(root.join("references/details.md"), "reference-sentinel").unwrap();
        let skill = SkillDefinition {
            id: "sample".into(),
            name: "示例".into(),
            description: Some("description-only".into()),
            aliases: vec![],
            tools: vec!["file_read".into(), "file_write".into()],
            mcps: vec![],
            body: "body-sentinel".into(),
            source_path: root.join("SKILL.md").to_string_lossy().into_owned(),
        };
        let mut session = SkillSession::new(vec![skill]);
        session.enable(vec![super::super::definitions::find("file_read")
            .unwrap()
            .clone()]);
        assert!(session
            .load(&ToolArgs::from_value(
                json!({"id":"sample","reference":"../outside.md"})
            ))
            .is_err());
        assert!(session.definitions().unwrap().is_empty());
        let result = session
            .load(&ToolArgs::from_value(json!({"id":"sample"})))
            .unwrap();
        assert_eq!(result["instructions"], "body-sentinel");
        assert_eq!(result["unavailableTools"], json!(["file_write"]));
        let result = session
            .load(&ToolArgs::from_value(
                json!({"id":"sample","reference":"references/details.md"}),
            ))
            .unwrap();
        assert_eq!(result["instructions"], "reference-sentinel");
        assert_eq!(session.definitions().unwrap().len(), 1);
    }
}
