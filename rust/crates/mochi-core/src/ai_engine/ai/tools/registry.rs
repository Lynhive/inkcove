//! 只向模型暴露当前宿主实际能执行的工具；advertise 按 handles 过滤定义表。

use std::sync::{Arc, Mutex};

use crate::agenda::AgendaStore;
use crate::app_settings::AppSettings;
use crate::git::GitService;
use crate::memory::MemoryStore;
use crate::search::SearchService;

use super::super::permission::{AiPermissionService, AiToolAction};
use super::host::ToolHost;
use super::{
    agenda_tools::AgendaToolExecutor, assist_tools::AssistToolExecutor,
    base_tools::BaseToolExecutor, canvas_tools::CanvasToolExecutor, core::CoreToolExecutor,
    document_tools::DocumentToolExecutor, git_tools::GitToolExecutor,
    memory_tools::MemoryToolExecutor, range_edit_tools::RangeEditToolExecutor,
    settings_tools::SettingsToolExecutor, shell_tools::ShellToolExecutor,
    sub_document_tools::SubDocumentToolExecutor,
    temporary_document_tools::TemporaryDocumentToolExecutor,
    workspace_tools::WorkspaceToolExecutor, ToolArgs, ToolExecutor, ToolOutcome, ToolRegistry,
};

/// HeadlessHost 不支持图形导出；此表供测试校验能力差异，不限制 AppHost。
pub const HOST_DEPENDENT: &[&str] = &[
    "console_input",
    "document_stream_edit",
    "document_export",
    "desktop_cards_get",
    "desktop_cards_update",
    "desktop_cards_batch",
    "desktop_cards_scan",
    "desktop_cards_components",
    "console_state",
    "console_navigate",
    "console_tabs",
    "console_workspace",
    "inbox_manage",
    "favorites_manage",
    "recent_manage",
    "unread_manage",
    "templates_manage",
    "base_manage",
    "canvas_manage",
    "comments_manage",
    "annotations_manage",
    "calendar_navigate",
    "desktop_cards_control",
    "workflow_open",
    "ai_sessions_manage",
    "agent_definitions_manage",
    "exam_manage",
    "pomodoro_manage",
    "plugins_manage",
    "marketplace_manage",
    "mapped_folders_manage",
    "workspace_transfer",
    "sync_manage",
    "updates_manage",
    "notifications_manage",
    "home_stats",
    "temporary_document_write",
    "temporary_document_read",
];

/// 组装完整工具集所需的服务依赖。
///
/// 记忆功能是否可用会明确标出：可选的记忆数据库不可用时，
/// 不能因此关闭普通对话，也不能显示无法使用的记忆工具。
/// 真需要精简工具集的场景（子 Agent、后台任务）用 Agent 配置的 `Selection` 表达，
/// 那是显式的、写在 `Agents/*.md` 里的、用户看得见的。
pub struct ToolServices {
    pub host: Arc<dyn ToolHost>,
    pub permissions: Arc<AiPermissionService>,
    pub git: Arc<GitService>,
    pub agenda: Arc<AgendaStore>,
    pub settings: Arc<AppSettings>,
    pub search: Arc<SearchService>,
    pub memory: Option<Arc<Mutex<MemoryStore>>>,
}

struct PackAwareConsoleExecutor {
    inner: super::console_tools::ConsoleToolExecutor,
    packs: crate::official_packs::InstalledPacks,
}

impl ToolExecutor for PackAwareConsoleExecutor {
    fn handles(&self, name: &str) -> bool {
        tool_enabled_for_packs(name, self.packs) && self.inner.handles(name)
    }

    fn required_actions(&self, name: &str, args: &ToolArgs) -> Vec<(AiToolAction, Option<String>)> {
        self.inner.required_actions(name, args)
    }

    fn call(&self, name: &str, args: &ToolArgs) -> ToolOutcome {
        self.inner.call(name, args)
    }
}

fn tool_enabled_for_packs(name: &str, packs: crate::official_packs::InstalledPacks) -> bool {
    use crate::official_packs::OfficialPackId;
    let name = super::definitions::canonical_name(name);
    if name.starts_with("desktop_cards_") {
        packs.supports(OfficialPackId::DesktopCards)
    } else if name.starts_with("workflow_") || name.starts_with("base_automation_") {
        packs.supports(OfficialPackId::Automations)
    } else if name == "pomodoro_manage" {
        packs.supports(OfficialPackId::Pomodoro)
    } else {
        true
    }
}

/// 把主线能力与已安装插件的执行器接进注册表。权限门由 `ToolRegistry` 统一强制，见 `super`。
pub fn build(services: &ToolServices) -> ToolRegistry {
    use crate::official_packs::{read_installed_packs_for_runtime, OfficialPackId};

    let packs = read_installed_packs_for_runtime(services.settings.store());
    let host = &services.host;
    let mut registry = ToolRegistry::new(services.permissions.clone())
        .with(Arc::new(super::web_search_tools::WebSearchExecutor(
            host.clone(),
        )))
        .with(Arc::new(PackAwareConsoleExecutor {
            inner: super::console_tools::ConsoleToolExecutor(host.clone()),
            packs,
        }))
        .with(Arc::new(TemporaryDocumentToolExecutor::new(host.clone())))
        .with(Arc::new(BaseToolExecutor::new(host.clone())))
        .with(Arc::new(CanvasToolExecutor::new(host.clone())))
        .with(Arc::new(
            CoreToolExecutor::new(host.clone()).with_search(services.search.clone()),
        ))
        .with(Arc::new(GitToolExecutor::new(
            host.clone(),
            services.git.clone(),
        )))
        .with(Arc::new(WorkspaceToolExecutor::new(host.clone())))
        .with(Arc::new(SettingsToolExecutor::new(
            services.settings.clone(),
            host.clone(),
        )))
        .with(Arc::new(DocumentToolExecutor::new(host.clone())))
        .with(Arc::new(
            super::document_backup_tools::DocumentBackupToolExecutor::new(host.clone()),
        ))
        .with(Arc::new(RangeEditToolExecutor::new(host.clone())))
        .with(Arc::new(
            SubDocumentToolExecutor::new(host.clone()).with_settings(services.settings.clone()),
        ))
        .with(Arc::new(ShellToolExecutor::new(host.clone())))
        .with(Arc::new(super::script_tools::ScriptToolExecutor::new(
            host.clone(),
        )))
        .with(Arc::new(AssistToolExecutor::new(host.clone())));

    if packs.supports(OfficialPackId::DesktopCards) {
        registry.register(Arc::new(super::desktop_tools::DesktopToolExecutor(
            host.clone(),
        )));
    }
    if packs.supports(OfficialPackId::Automations) {
        registry.register(Arc::new(super::workflow_tools::WorkflowToolExecutor::new(
            host.clone(),
        )));
        registry.register(Arc::new(
            super::base_automation_tools::BaseAutomationToolExecutor::new(host.clone()),
        ));
    }
    if packs.supports(OfficialPackId::Agenda) {
        registry.register(Arc::new(
            AgendaToolExecutor::new(services.agenda.clone())
                .with_settings(services.settings.clone()),
        ));
        registry.register(Arc::new(
            super::agenda_document_tools::AgendaDocumentToolExecutor::new(
                host.clone(),
                services.agenda.clone(),
            ),
        ));
    }
    if let Some(memory) = &services.memory {
        registry.register(Arc::new(
            MemoryToolExecutor::new(memory.clone(), host.clone())
                .with_settings(services.settings.clone()),
        ));
    }
    let skills = crate::ai::agent_config::AgentConfigService::new(host.workspace_root())
        .load_available_skills()
        .into_iter()
        .filter(|skill| skill_enabled_for_packs(&skill.id, packs))
        .map(|mut skill| {
            skill
                .tools
                .retain(|name| tool_enabled_for_packs(name, packs));
            skill
        })
        .collect();
    registry.install_skills(skills);
    registry
}

fn skill_enabled_for_packs(skill_id: &str, packs: crate::official_packs::InstalledPacks) -> bool {
    use crate::official_packs::OfficialPackId;
    match skill_id {
        "日程规划规范" | "日程总结与证据" | "日报格式" | "日程文档关联" => {
            packs.supports(OfficialPackId::Agenda)
        }
        "桌面卡片" | "桌面卡片快速创建" => packs.supports(OfficialPackId::DesktopCards),
        "工作流" | "多维表格自动化" => packs.supports(OfficialPackId::Automations),
        "番茄钟" => packs.supports(OfficialPackId::Pomodoro),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::agent_config::Selection;
    use crate::ai::tools::definitions;
    use crate::ai::tools::host::HeadlessHost;
    use crate::metadata_index::MetadataIndexService;
    use crate::settings::SettingsService;
    use std::collections::BTreeMap;

    struct Fixture {
        registry: ToolRegistry,
        root: crate::test_support::TempWorkspace,
    }

    fn fixture(tag: &str) -> Fixture {
        fixture_with_memory_and_setting(tag, true, true)
    }
    fn fixture_with_memory(tag: &str, available: bool) -> Fixture {
        fixture_with_memory_and_setting(tag, available, false)
    }
    fn fixture_with_memory_and_setting(
        tag: &str,
        available: bool,
        memory_writes_enabled: bool,
    ) -> Fixture {
        let root = crate::test_support::TempWorkspace::tagged("mochi-registry", tag);

        let index = Arc::new(MetadataIndexService::new(&root));
        let settings = Arc::new(AppSettings::new(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        )))));
        if memory_writes_enabled {
            settings.write(
                crate::app_settings::descriptor("ai.memoryAutoExtract").unwrap(),
                &crate::app_settings::SettingValue::Bool(true),
            );
        }
        let services = ToolServices {
            host: Arc::new(HeadlessHost::new(&root)),
            permissions: Arc::new(AiPermissionService::new(&root)),
            git: Arc::new(GitService::new(&root)),
            agenda: Arc::new(AgendaStore::new(&root)),
            settings,
            search: Arc::new(SearchService::new(&root, index)),
            memory: available.then(|| Arc::new(Mutex::new(MemoryStore::open(&root).unwrap()))),
        };
        Fixture {
            root,
            registry: build(&services),
        }
    }

    #[test]
    fn unavailable_memory_removes_only_memory_tools_from_advertising() {
        let f = fixture_with_memory("no-memory", false);
        let tools = f.registry.advertise(&Selection::All, &BTreeMap::new());
        assert!(tools.iter().any(|t| t.function.name == "file_read"));
        assert!(tools
            .iter()
            .any(|t| t.function.name == "workspace_get_state"));
        assert!(!tools.iter().any(|t| t.function.name.starts_with("memory_")));
        assert!(!MemoryStore::db_path(&f.root).exists());
    }

    /// 除依赖宿主的工具外，定义表中的每个工具都应有执行器。
    #[test]
    fn every_defined_tool_has_an_executor_except_known_gaps() {
        let f = fixture("coverage");
        let missing: Vec<&str> = definitions::names()
            .into_iter()
            .filter(|n| !f.registry.handles(n))
            .collect();
        assert_eq!(
            missing
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>(),
            HOST_DEPENDENT
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>(),
            "定义表与执行器对不上。缺执行器的是 {missing:?}，宿主依赖工具是 {HOST_DEPENDENT:?}"
        );
    }

    /// 注册表向模型公开的每个工具都应有对应的执行器。
    #[test]
    fn advertised_names_are_all_executable() {
        let f = fixture("advertise");
        let advertised = f.registry.advertise(&Selection::All, &BTreeMap::new());
        assert!(!advertised.is_empty());
        for tool in &advertised {
            assert!(
                f.registry.handles(&tool.function.name),
                "{} 被广告给模型了，但没有执行器",
                tool.function.name
            );
        }
        assert_eq!(
            advertised.len(),
            definitions::count() - HOST_DEPENDENT.len(),
            "广告数 = 定义数 - 已知缺口数"
        );
    }

    /// 未实现的工具不能下发给模型清单，否则模型发起调用时会收到「未知工具」错误。
    #[test]
    fn unimplemented_tools_are_defined_but_never_advertised() {
        let f = fixture("gap");
        for name in HOST_DEPENDENT {
            assert!(
                definitions::find(name).is_some(),
                "{name} 应该还在定义表里（上游确实有这个工具）"
            );
            assert!(
                !f.registry
                    .advertise(&Selection::All, &BTreeMap::new())
                    .iter()
                    .any(|t| &t.function.name == name),
                "{name} 没有执行器，不该广告给模型"
            );
        }
    }

    /// 即使 Agent 显式指定了未实现的工具名，也不能暴露给模型，
    /// 避免 `Agents/*.md` 的配置声明出不存在的运行时能力。
    #[test]
    fn an_explicit_selection_cannot_resurrect_an_unimplemented_tool() {
        let f = fixture("gap-selection");
        let picked = f.registry.advertise(
            &Selection::List(vec!["document_export".into(), "file_read".into()]),
            &BTreeMap::new(),
        );
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].function.name, "file_read");
    }

    #[test]
    fn advertise_respects_selection_and_description_overrides() {
        let f = fixture("select");
        let mut overrides = BTreeMap::new();
        overrides.insert("file_read".to_string(), "用户改写过的说明".to_string());

        let picked = f.registry.advertise(
            &Selection::List(vec!["file_read".into(), "git_commit".into()]),
            &overrides,
        );
        assert_eq!(picked.len(), 2);
        assert!(picked[0]
            .function
            .description
            .starts_with("用户改写过的说明\n"));
        assert!(picked[0]
            .function
            .description
            .contains("当前安装版工具契约"));
        assert!(picked[0].function.description.contains("originalHash"));
        assert_ne!(picked[1].function.description, "用户改写过的说明");
    }

    /// 组装顺序不能让某个执行器抢走别人的工具名（`handles` 是先到先得的）。
    #[test]
    fn no_two_executors_claim_the_same_tool() {
        let f = fixture("overlap");
        for name in definitions::names() {
            let claims = f.registry.executor_count_for(name);
            assert!(claims <= 1, "{name} 被 {claims} 个执行器同时认领了");
        }
    }

    /// 每组抽查一个工具实际执行，确认注册表已正确接入执行器（不仅验证 `handles` 匹配）。
    #[test]
    fn one_tool_from_each_group_actually_runs() {
        let f = fixture("smoke");
        for name in [
            "folder_list",         // 核心工具
            "git_history",         // Git 工具
            "agenda_overview",     // 日程待办工具
            "workspace_get_state", // 工作区工具
            "settings_list",       // 设置工具
            "comment_list",        // 文档工具
            "memory_search",       // 记忆工具
            "inkcove_docs",        // 辅助工具
        ] {
            let call = crate::ai::models::AiToolCall {
                id: "c".into(),
                kind: "function".into(),
                function: crate::ai::models::AiToolFunction {
                    name: name.into(),
                    arguments: "{}".into(),
                },
            };
            let out = f.registry.execute(&call);
            assert!(!out.contains("未知工具"), "{name} 没被接进注册表: {out}");
        }
    }

    // ---------- 与 Agent 运行时的接缝 ----------
    //
    // 注册表与 Agent 循环的工具调用集成测试。

    /// 按脚本吐响应的假模型，并记录每轮收到的 transcript。
    struct ScriptedModel {
        script: std::cell::RefCell<Vec<crate::ai::models::AiCompletionResponse>>,
        seen: std::cell::RefCell<Vec<Vec<crate::ai::models::AiMessage>>>,
        tool_names: std::cell::RefCell<Vec<Vec<String>>>,
    }

    impl crate::ai::agent_runner::ModelClient for ScriptedModel {
        fn complete(
            &self,
            request: &crate::ai::models::AiCompletionRequest,
            _: &mut dyn FnMut(crate::ai::models::AiStreamChunk),
        ) -> Result<crate::ai::models::AiCompletionResponse, crate::ai::models::AiError> {
            self.seen.borrow_mut().push(request.messages.clone());
            self.tool_names.borrow_mut().push(
                request
                    .tools
                    .iter()
                    .map(|t| t.function.name.clone())
                    .collect(),
            );
            let mut script = self.script.borrow_mut();
            assert!(!script.is_empty(), "循环没按预期停下来");
            Ok(script.remove(0))
        }
    }

    fn scripted(script: Vec<crate::ai::models::AiCompletionResponse>) -> ScriptedModel {
        ScriptedModel {
            script: std::cell::RefCell::new(script),
            seen: std::cell::RefCell::new(Vec::new()),
            tool_names: std::cell::RefCell::new(Vec::new()),
        }
    }

    fn wants(name: &str, arguments: &str) -> crate::ai::models::AiCompletionResponse {
        crate::ai::models::AiCompletionResponse {
            finish_reason: "tool_calls".into(),
            tool_calls: vec![crate::ai::models::AiToolCall {
                id: "c1".into(),
                kind: "function".into(),
                function: crate::ai::models::AiToolFunction {
                    name: name.into(),
                    arguments: arguments.into(),
                },
            }],
            ..Default::default()
        }
    }

    fn agent_request(text: &str, registry: &ToolRegistry) -> crate::ai::agent_runner::AgentRequest {
        crate::ai::agent_runner::AgentRequest {
            messages: vec![crate::ai::models::AiMessage::new("user", text)],
            tools: registry.advertise(&Selection::All, &BTreeMap::new()),
            ..Default::default()
        }
    }

    /// Agent 通过工具注册表读取产品文档，并将结果传给下一轮模型请求。
    #[test]
    fn the_agent_loop_drives_the_real_registry() {
        let f = fixture("e2e");
        let model = scripted(vec![
            wants("inkcove_docs", r#"{"topic":"shortcuts"}"#),
            crate::ai::models::AiCompletionResponse {
                content: "快捷键说明如上".into(),
                ..Default::default()
            },
        ]);

        let out = crate::ai::agent_runner::run(
            &model,
            &f.registry,
            &agent_request("墨池有哪些快捷键", &f.registry),
            |_| {},
        )
        .unwrap();

        assert_eq!(out.response.content, "快捷键说明如上");
        let tool_msg = out.transcript.iter().find(|m| m.role == "tool").unwrap();
        let payload: serde_json::Value =
            serde_json::from_str(tool_msg.content.as_deref().unwrap()).unwrap();
        assert_eq!(payload["ok"], true, "{payload}");
        assert!(
            payload["data"]["content"].as_str().unwrap().len() > 50,
            "产品文档正文应超过 50 字节"
        );
    }

    #[test]
    fn skill_loading_reveals_only_its_tools_on_the_next_model_round() {
        let mut f = fixture("progressive-rounds");
        let eligible = f.registry.advertise(&Selection::All, &BTreeMap::new());
        let initial_available = eligible
            .iter()
            .filter(|tool| {
                super::super::skill_tools::INITIAL.contains(&tool.function.name.as_str())
            })
            .count();
        f.registry
            .restrict_to(eligible.iter().map(|t| t.function.name.clone()));
        f.registry.enable_progressive(eligible);
        let model = scripted(vec![
            wants("inkcove_docs", r#"{"topic":"shortcuts"}"#), // 不能跳过发现阶段直接猜测工具名称。
            wants("skill_load", r#"{"id":"Inkcove产品知识"}"#),
            wants("inkcove_docs", r#"{"topic":"shortcuts"}"#),
            crate::ai::models::AiCompletionResponse {
                content: "已查证".into(),
                ..Default::default()
            },
        ]);
        let out = crate::ai::agent_runner::run(
            &model,
            &f.registry,
            &agent_request("查快捷键", &f.registry),
            |_| {},
        )
        .unwrap();
        let requests = model.tool_names.borrow();
        assert_eq!(requests[0].len(), initial_available);
        assert!(!requests[1].contains(&"inkcove_docs".into()));
        assert!(requests[2].contains(&"inkcove_docs".into()));
        assert!(!requests[2].contains(&"shell_run".into()));
        let results = out
            .transcript
            .iter()
            .filter(|m| m.role == "tool")
            .map(|m| {
                serde_json::from_str::<serde_json::Value>(m.content.as_deref().unwrap()).unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(results[0]["ok"], false);
        assert_eq!(results[1]["ok"], true);
        assert_eq!(results[2]["ok"], true);
    }

    #[test]
    fn restored_skill_tools_stay_within_the_current_agent_selection() {
        let mut f = fixture("restore-skill-ceiling");
        let source = f.root.join("Agent配置/Skills/工作区读取/SKILL.md");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "当前工作区读取能力").unwrap();
        f.registry
            .add_skills(vec![crate::ai::agent_config::SkillDefinition {
                id: "工作区读取".into(),
                name: "工作区读取".into(),
                description: Some("读取文件".into()),
                aliases: vec![],
                tools: vec!["file_read".into(), "file_write".into()],
                mcps: vec![],
                body: "读取文件".into(),
                source_path: crate::paths::forward_slash_path(&source),
            }]);
        let eligible = f.registry.advertise(
            &Selection::List(vec![
                "skill_list".into(),
                "skill_load".into(),
                "file_read".into(),
            ]),
            &BTreeMap::new(),
        );
        f.registry
            .restrict_to(eligible.iter().map(|tool| tool.function.name.clone()));
        f.registry.enable_progressive(eligible);

        let restored = f.registry.restore_loaded_skills(&["工作区读取".into()]);

        assert_eq!(restored.len(), 1);
        assert!(f.registry.handles("file_read"));
        assert!(!f.registry.handles("file_write"));
    }

    #[test]
    fn restoring_a_skill_rechecks_visibility_of_its_source() {
        let mut f = fixture("restore-hidden-skill");
        let source = f.root.join("secret/Skills/私密/SKILL.md");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "私密 Skill").unwrap();
        f.registry
            .add_skills(vec![crate::ai::agent_config::SkillDefinition {
                id: "私密Skill".into(),
                name: "私密 Skill".into(),
                description: Some("读取文件".into()),
                aliases: vec![],
                tools: vec!["file_read".into()],
                mcps: vec![],
                body: "私密 Skill 指引".into(),
                source_path: crate::paths::forward_slash_path(&source),
            }]);
        f.registry
            .permissions()
            .set_folder_permission(
                &source.to_string_lossy(),
                crate::ai::permission::AiPermissionLevel::Invisible,
            )
            .unwrap();
        let eligible = f.registry.advertise(
            &Selection::List(vec![
                "skill_list".into(),
                "skill_load".into(),
                "file_read".into(),
            ]),
            &BTreeMap::new(),
        );
        f.registry
            .restrict_to(eligible.iter().map(|tool| tool.function.name.clone()));
        f.registry.enable_progressive(eligible);

        let restored = f.registry.restore_loaded_skills(&["私密Skill".into()]);

        assert!(restored.is_empty());
        assert!(f.registry.loaded_skills().is_empty());
        assert!(!f.registry.handles("file_read"));
    }

    #[test]
    fn skill_loading_respects_the_agent_ceiling_host_availability_and_permissions() {
        let mut f = fixture_with_memory("progressive-ceiling", false);
        let eligible = f.registry.advertise(
            &Selection::List(vec![
                "skill_list".into(),
                "skill_load".into(),
                "file_read".into(),
            ]),
            &BTreeMap::new(),
        );
        f.registry
            .restrict_to(eligible.iter().map(|t| t.function.name.clone()));
        f.registry.enable_progressive(eligible);
        let result = f
            .registry
            .execute(&wants("skill_load", r#"{"id":"工作区文件"}"#).tool_calls[0]);
        let result: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(result["data"]["tools"], serde_json::json!(["file_read"]));
        assert!(!f.registry.handles("file_write"));
        assert!(!f.registry.handles("memory_write"));
        std::fs::write(f.root.join("secret.md"), "secret").unwrap();
        f.registry
            .permissions()
            .set_folder_permission(
                &f.root.to_string_lossy(),
                crate::ai::permission::AiPermissionLevel::Invisible,
            )
            .unwrap();
        let result: serde_json::Value = serde_json::from_str(
            &f.registry
                .execute(&wants("file_read", r#"{"path":"secret.md"}"#).tool_calls[0]),
        )
        .unwrap();
        assert_eq!(result["ok"], false);
    }

    /// 权限校验在循环中同样生效；被拒绝时向模型返回 `ok:false` 结果而不中断整轮，
    /// 以便模型按提示词要求向用户说明权限受限。
    #[test]
    fn a_denied_tool_comes_back_as_an_error_result_not_an_abort() {
        let f = fixture("e2e-denied");
        let secret = f.root.join("私密");
        std::fs::create_dir_all(&secret).unwrap();
        f.registry
            .permissions()
            .set_folder_permission(
                &secret.to_string_lossy(),
                crate::ai::permission::AiPermissionLevel::ReadOnly,
            )
            .unwrap();

        let model = scripted(vec![
            wants("file_write", r#"{"path":"私密/a.md","content":"x"}"#),
            crate::ai::models::AiCompletionResponse {
                content: "该位置的 AI 权限受限".into(),
                ..Default::default()
            },
        ]);

        let out = crate::ai::agent_runner::run(
            &model,
            &f.registry,
            &agent_request("往私密目录写点东西", &f.registry),
            |_| {},
        )
        .unwrap();

        assert_eq!(
            out.response.content, "该位置的 AI 权限受限",
            "循环不该被中断"
        );
        let tool_msg = out.transcript.iter().find(|m| m.role == "tool").unwrap();
        let payload: serde_json::Value =
            serde_json::from_str(tool_msg.content.as_deref().unwrap()).unwrap();
        assert_eq!(payload["ok"], false, "{payload}");
        assert!(
            payload["error"].as_str().unwrap().contains("只读"),
            "{payload}"
        );
        assert!(!secret.join("a.md").exists(), "被拒的写入绝不能落盘");
    }

    /// 广告给模型的工具清单就是注册表能执行的那些，一个不多一个不少。
    #[test]
    fn what_the_agent_advertises_is_exactly_what_it_can_run() {
        let f = fixture("e2e-advertise");
        let request = agent_request("随便", &f.registry);
        assert_eq!(
            request.tools.len(),
            definitions::count() - HOST_DEPENDENT.len()
        );
        for tool in &request.tools {
            let call = crate::ai::models::AiToolCall {
                id: "c".into(),
                kind: "function".into(),
                function: crate::ai::models::AiToolFunction {
                    name: tool.function.name.clone(),
                    arguments: "{}".into(),
                },
            };
            assert!(
                !f.registry.execute(&call).contains("未知工具"),
                "广告了 {} 却执行不了",
                tool.function.name
            );
        }
    }

    #[test]
    fn empty_plugin_installation_keeps_agenda_tools_and_skills_with_runtime_permissions() {
        struct ConsoleHost {
            root: std::path::PathBuf,
            calls: Mutex<Vec<String>>,
        }
        impl ToolHost for ConsoleHost {
            fn workspace_root(&self) -> &std::path::Path {
                &self.root
            }
            fn supports_console(&self) -> bool {
                true
            }
            fn console(&self, name: &str, _: &serde_json::Value) -> ToolOutcome {
                self.calls.lock().unwrap().push(name.into());
                Ok(serde_json::json!({ "tool": name }))
            }
        }

        let root = crate::test_support::TempWorkspace::new("mochi-registry-packs-");

        let store = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
        crate::official_packs::write_installed_packs(
            &store,
            crate::official_packs::InstalledPacks::EMPTY,
        );

        let index = Arc::new(MetadataIndexService::new(&root));
        let host = Arc::new(ConsoleHost {
            root: root.to_path_buf(),
            calls: Mutex::new(Vec::new()),
        });
        let services = ToolServices {
            host: host.clone(),
            permissions: Arc::new(AiPermissionService::new(&root)),
            git: Arc::new(GitService::new(&root)),
            agenda: Arc::new(AgendaStore::new(&root)),
            settings: Arc::new(AppSettings::new(store)),
            search: Arc::new(SearchService::new(&root, index)),
            memory: None,
        };
        let registry = build(&services);
        let advertised = registry.advertise(&Selection::All, &BTreeMap::new());
        assert!(advertised.iter().any(|t| t.function.name == "file_read"));
        for name in ["agenda_overview", "agenda_batch", "agenda_report_context"] {
            assert!(advertised.iter().any(|t| t.function.name == name));
        }
        assert!(!advertised
            .iter()
            .any(|t| t.function.name.starts_with("workflow_")
                || t.function.name.starts_with("base_automation_")
                || t.function.name.starts_with("desktop_cards_")
                || t.function.name == "pomodoro_manage"));
        assert!(advertised.iter().any(|t| t.function.name == "exam_manage"));
        assert!(!registry.handles("pomodoro_manage"));
        let unavailable: serde_json::Value = serde_json::from_str(
            &registry.execute(&wants("pomodoro_manage", r#"{"action":"get"}"#).tool_calls[0]),
        )
        .unwrap();
        assert_eq!(unavailable["ok"], false, "{unavailable}");
        assert!(host.calls.lock().unwrap().is_empty());
        let exam: serde_json::Value = serde_json::from_str(
            &registry.execute(&wants("exam_manage", r#"{"action":"get"}"#).tool_calls[0]),
        )
        .unwrap();
        assert_eq!(exam["ok"], true, "{exam}");
        assert_eq!(host.calls.lock().unwrap().as_slice(), ["exam_manage"]);

        let skill_list_raw = registry.execute(&wants("skill_list", "{}").tool_calls[0]);
        let skill_json: serde_json::Value = serde_json::from_str(&skill_list_raw).unwrap();
        let skill_ids: Vec<&str> = skill_json["data"]["skills"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s["id"].as_str())
            .collect();
        assert!(skill_ids.contains(&"工作区文件"));
        for id in ["日程规划规范", "日程总结与证据", "日报格式", "日程文档关联"]
        {
            assert!(skill_ids.contains(&id), "主线日程技能 {id} 应保持可用");
        }
        assert!(!skill_ids.contains(&"工作流"));
        assert!(!skill_ids.contains(&"多维表格自动化"));
        assert!(!skill_ids.contains(&"桌面卡片"));
        assert!(!skill_ids.contains(&"桌面卡片快速创建"));
        assert!(!skill_ids.contains(&"番茄钟"));
        assert!(skill_ids.contains(&"学习与专注"));
        let loaded: serde_json::Value = serde_json::from_str(
            &registry.execute(&wants("skill_load", r#"{"id":"日程规划规范"}"#).tool_calls[0]),
        )
        .unwrap();
        assert_eq!(loaded["ok"], true, "{loaded}");
        assert!(loaded["data"]["tools"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("agenda_batch")));

        let overview: serde_json::Value =
            serde_json::from_str(&registry.execute(&wants("agenda_overview", "{}").tool_calls[0]))
                .unwrap();
        assert_eq!(overview["ok"], true, "{overview}");

        let create = wants(
            "agenda_batch",
            r#"{"operations":[{"op":"create","kind":"task","title":"主线日程"}]}"#,
        );
        let mut actions = registry.permissions().action_permissions();
        actions.set(crate::ai::permission::AiToolAction::WriteFile, false);
        registry
            .permissions()
            .set_action_permissions(actions.clone());
        let denied: serde_json::Value =
            serde_json::from_str(&registry.execute(&create.tool_calls[0])).unwrap();
        assert_eq!(denied["ok"], false, "{denied}");
        assert!(
            denied["error"]
                .as_str()
                .unwrap()
                .contains(&mochi_i18n::text("core.ai.permission.action.write_file")),
            "{denied}"
        );
        assert!(services.agenda.load().unwrap().tasks.is_empty());
        let denied_exam: serde_json::Value = serde_json::from_str(
            &registry.execute(&wants("exam_manage", r#"{"action":"answer"}"#).tool_calls[0]),
        )
        .unwrap();
        assert_eq!(denied_exam["ok"], false, "{denied_exam}");
        assert_eq!(host.calls.lock().unwrap().as_slice(), ["exam_manage"]);

        actions.set(crate::ai::permission::AiToolAction::WriteFile, true);
        registry.permissions().set_action_permissions(actions);
        let allowed: serde_json::Value =
            serde_json::from_str(&registry.execute(&create.tool_calls[0])).unwrap();
        assert_eq!(allowed["ok"], true, "{allowed}");

        let mut packs = crate::official_packs::InstalledPacks::EMPTY;
        packs.insert(crate::official_packs::OfficialPackId::Pomodoro);
        crate::official_packs::write_installed_packs(services.settings.store(), packs);
        let installed = build(&services);
        assert!(installed.handles("pomodoro_manage"));
        let timer: serde_json::Value = serde_json::from_str(
            &installed.execute(&wants("pomodoro_manage", r#"{"action":"get"}"#).tool_calls[0]),
        )
        .unwrap();
        assert_eq!(timer["ok"], true, "{timer}");
        assert_eq!(
            host.calls.lock().unwrap().last().unwrap(),
            "pomodoro_manage"
        );
    }
}
