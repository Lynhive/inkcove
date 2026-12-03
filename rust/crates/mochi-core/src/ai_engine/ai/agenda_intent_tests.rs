use super::runtime_config;
use crate::ai::{
    agent_config::{skill_catalog, AgentConfigService, Selection},
    tools::{
        definitions,
        skill_tools::{SkillSession, SkillToolExecutor},
        ToolArgs, ToolExecutor,
    },
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
};

const AGENDA_INTENT_GUIDANCE: &str = crate::ai::tools::agenda_tools::INTENT_GUIDANCE;
const AGENDA_INTENT_TOOL_NOTE: &str = crate::ai::tools::agenda_tools::INTENT_TOOL_NOTE;

struct TempWorkspace(crate::test_support::TempWorkspace);

impl std::ops::Deref for TempWorkspace {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<Path> for TempWorkspace {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

fn temp_workspace() -> TempWorkspace {
    let root = crate::test_support::TempWorkspace::new("mochi-agenda-intent-");
    TempWorkspace(root)
}

fn write_agent(root: &Path, id: &str, frontmatter: &str) {
    let path = root
        .join("Agent配置")
        .join("Agents")
        .join(format!("{id}.md"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, frontmatter).unwrap();
}

fn intent_occurrences(text: &str) -> usize {
    text.match_indices(AGENDA_INTENT_GUIDANCE).count()
}

fn call_load_skill(root: &Path, eligible_names: &[&str]) -> (Value, Arc<Mutex<SkillSession>>) {
    let skills = AgentConfigService::new(root).load_available_skills();
    let session = Arc::new(Mutex::new(SkillSession::new(skills)));
    let eligible = eligible_names
        .iter()
        .map(|name| definitions::find(name).unwrap().clone())
        .collect();
    session.lock().unwrap().enable(eligible);
    let executor = SkillToolExecutor(session.clone());
    let result = executor
        .call(
            "skill_load",
            &ToolArgs::from_value(json!({"id":"日程规划规范"})),
        )
        .unwrap();
    (result, session)
}

#[test]
fn progressive_runtime_adds_intent_guidance_for_default_and_selected_mutation_tools() {
    let default = runtime_config::load(&temp_workspace(), None, "是的");
    assert!(default.progressive);
    assert!(default.tools.contains("agenda_batch"));
    assert!(default.system_prompt.contains(AGENDA_INTENT_GUIDANCE));

    let root = temp_workspace();
    write_agent(
        &root,
        "渐进日程",
        "---\nname: 渐进日程\nskillRouting: progressive\ntools: [agenda_plan_day]\n---\n按需披露日程能力。",
    );
    let progressive = runtime_config::load(&root, Some("渐进日程"), "是的");
    assert!(progressive.progressive);
    assert!(progressive.tools.contains("agenda_plan_day"));
    assert!(progressive.system_prompt.contains(AGENDA_INTENT_GUIDANCE));
}

#[test]
fn explicit_runtime_adds_intent_guidance_when_mutation_tools_are_selected() {
    let root = temp_workspace();
    write_agent(
        &root,
        "显式日程",
        "---\nname: 显式日程\nskillRouting: explicit\ntools: [agenda_batch]\n---\n管理日程。",
    );

    let config = runtime_config::load(&root, Some("显式日程"), "是的");
    assert!(!config.progressive);
    assert!(config.tools.contains("agenda_batch"));
    assert!(config.system_prompt.contains(AGENDA_INTENT_GUIDANCE));
}

#[test]
fn read_only_runtime_does_not_receive_mutation_intent_guidance() {
    let root = temp_workspace();
    write_agent(
        &root,
        "只读日程",
        "---\nname: 只读日程\nskillRouting: explicit\ntools: [agenda_overview, agenda_list]\n---\n只查看日程。",
    );

    let config = runtime_config::load(&root, Some("只读日程"), "是的");
    assert!(!config.progressive);
    assert!(config.tools.contains("agenda_overview"));
    assert!(!config.tools.contains("agenda_batch"));
    assert!(!config.system_prompt.contains(AGENDA_INTENT_GUIDANCE));
}

#[test]
fn legacy_agenda_skill_load_adds_guidance_only_for_allowed_mutations_and_preserves_file() {
    let root = temp_workspace();
    let legacy_body = "旧版日程说明保留标记：legacy-agenda-body。";
    let source = root
        .join("Agent配置")
        .join("Skills")
        .join("日程规划规范")
        .join("SKILL.md");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    let original_file =
        format!("---\nname: 日程规划规范\ndescription: 旧版日程能力\n---\n{legacy_body}");
    std::fs::write(&source, &original_file).unwrap();

    let (loaded, session) = call_load_skill(&root, &["agenda_batch"]);
    let instructions = loaded["instructions"].as_str().unwrap();
    assert!(instructions.starts_with("当前日程工具契约"));
    assert!(instructions.contains(legacy_body));
    assert_eq!(intent_occurrences(instructions), 1);
    assert_eq!(loaded["tools"], json!(["agenda_batch"]));
    assert!(loaded["unavailableTools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|name| name == "agenda_plan_day"));
    assert!(session.lock().unwrap().allows("agenda_batch"));
    assert!(!session.lock().unwrap().allows("agenda_plan_day"));
    assert_eq!(
        session
            .lock()
            .unwrap()
            .skills
            .iter()
            .find(|skill| skill.id == "日程规划规范")
            .unwrap()
            .body,
        legacy_body
    );
    assert_eq!(std::fs::read_to_string(&source).unwrap(), original_file);

    let (read_only, read_only_session) = call_load_skill(&root, &["agenda_overview"]);
    assert_eq!(read_only["instructions"], legacy_body);
    assert_eq!(read_only["tools"], json!(["agenda_overview"]));
    assert!(read_only["unavailableTools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|name| name == "agenda_batch"));
    assert!(!read_only_session.lock().unwrap().allows("agenda_batch"));
    assert_eq!(std::fs::read_to_string(&source).unwrap(), original_file);
}

#[test]
fn current_bundled_agenda_skill_does_not_duplicate_its_guidance_on_load() {
    let skill = skill_catalog::bundled_skills()
        .into_iter()
        .find(|skill| skill.id == "日程规划规范")
        .unwrap();
    assert!(skill.body.contains(AGENDA_INTENT_GUIDANCE));
    let session = Arc::new(Mutex::new(SkillSession::new(vec![skill.clone()])));
    session
        .lock()
        .unwrap()
        .enable(vec![definitions::find("agenda_batch").unwrap().clone()]);
    let executor = SkillToolExecutor(session.clone());
    let loaded = executor
        .call(
            "skill_load",
            &ToolArgs::from_value(json!({"id":"日程规划规范"})),
        )
        .unwrap();

    assert_eq!(
        intent_occurrences(loaded["instructions"].as_str().unwrap()),
        1
    );
    assert_eq!(
        session.lock().unwrap().skills[0].body,
        skill.body,
        "加载时只扩展回执，不能改写会话中保存的技能正文"
    );
}

#[test]
fn agenda_mutating_definitions_and_custom_overrides_keep_the_current_intent_note() {
    let overrides = BTreeMap::from([("agenda_batch".to_owned(), "用户自定义日程说明".to_owned())]);
    let original_overrides = overrides.clone();
    let selection = Selection::List(
        [
            "agenda_overview",
            "agenda_batch",
            "agenda_plan_day",
            "agenda_apply_change",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    );
    let original_selection = selection.clone();
    let resolved = definitions::resolve(&selection, &overrides);

    for name in ["agenda_batch", "agenda_plan_day"] {
        let description = &resolved
            .iter()
            .find(|tool| tool.function.name == name)
            .unwrap()
            .function
            .description;
        assert!(description.contains(AGENDA_INTENT_TOOL_NOTE), "{name}");
        assert_eq!(
            description.match_indices(AGENDA_INTENT_TOOL_NOTE).count(),
            1
        );
    }
    let custom = &resolved
        .iter()
        .find(|tool| tool.function.name == "agenda_batch")
        .unwrap()
        .function
        .description;
    assert!(custom.starts_with("用户自定义日程说明"));
    assert!(custom.contains(AGENDA_INTENT_TOOL_NOTE));
    let read_only = &resolved
        .iter()
        .find(|tool| tool.function.name == "agenda_overview")
        .unwrap()
        .function
        .description;
    assert!(!read_only.contains(AGENDA_INTENT_TOOL_NOTE));
    assert_eq!(
        resolved
            .iter()
            .find(|tool| tool.function.name == "agenda_apply_change")
            .unwrap()
            .function
            .description,
        definitions::find("agenda_apply_change")
            .unwrap()
            .function
            .description,
        "internal approval remains a separate contract"
    );
    assert_eq!(selection, original_selection);
    assert_eq!(overrides, original_overrides);
}
