//! 桌面工具经 UI 宿主执行，编辑就不会和它未保存的布局赛跑。
use super::{host::ToolHost, ToolArgs, ToolExecutor, ToolOutcome};
use crate::{
    ai::{models::AiToolDefinition, permission::AiToolAction},
    desktop_cards::{DesktopConfig, Module},
};
use serde_json::{json, Value};
use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

#[path = "desktop_components.rs"]
mod components;
#[path = "desktop_scan.rs"]
mod scan;
#[path = "desktop_templates.rs"]
mod templates;

pub const GUIDE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/desktop-cards/SKILL.md"
));
pub fn quick_create_guide() -> &'static str {
    if mochi_i18n::locale() == "en" {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/console-skills/desktop-quick-create/SKILL.en.md"
        ))
    } else {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/console-skills/desktop-quick-create/SKILL.md"
        ))
    }
}
pub struct DesktopToolExecutor(pub Arc<dyn ToolHost>);
impl ToolExecutor for DesktopToolExecutor {
    fn handles(&self, name: &str) -> bool {
        name == "desktop_cards_templates"
            || (self.0.supports_desktop_cards()
                && matches!(
                    name,
                    "desktop_cards_get"
                        | "desktop_cards_update"
                        | "desktop_cards_batch"
                        | "desktop_cards_scan"
                        | "desktop_cards_components"
                ))
    }
    fn required_actions(&self, name: &str, args: &ToolArgs) -> Vec<(AiToolAction, Option<String>)> {
        if matches!(name, "desktop_cards_update" | "desktop_cards_batch")
            || (name == components::NAME && components::writes(args.value()))
        {
            vec![(AiToolAction::ModifySettings, None)]
        } else if name == "desktop_cards_scan" {
            vec![(
                AiToolAction::ReadFile,
                scan::requested_path(args.value()).ok(),
            )]
        } else {
            vec![]
        }
    }
    fn call(&self, name: &str, args: &ToolArgs) -> ToolOutcome {
        if name == "desktop_cards_templates" {
            return Ok(templates::catalog());
        }
        if name == "desktop_cards_scan" {
            return scan::scan(args.value(), self.0.workspace_root());
        }
        if name == components::NAME {
            return components::call(self.0.workspace_root(), args.value());
        }
        self.0.desktop_cards(name, args.value())
    }
}
pub fn snapshot(config: &DesktopConfig) -> Value {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(config).unwrap().hash(&mut hash);
    json!({"revision":format!("{:016x}",hash.finish()),"config":config,"displayContext":crate::desktop_cards::display::layout_context()})
}
pub fn update(current: &DesktopConfig, args: &Value) -> Result<DesktopConfig, String> {
    if args["revision"] != snapshot(current)["revision"] {
        return Err("卡片已被修改，请重新读取后合并变更".into());
    }
    let raw = args.get("config").ok_or("缺少 config")?;
    if raw.to_string().len() > crate::desktop_cards::MAX_CONFIG_BYTES {
        return Err("卡片配置过大".into());
    }
    let next: DesktopConfig = serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
    next.validate().map_err(|e| e.to_string())?;
    for card in &next.cards {
        for page in &card.pages {
            if let Some(old) = current
                .cards
                .iter()
                .flat_map(|c| &c.pages)
                .find(|p| p.id == page.id)
            {
                if old.module != page.module {
                    return Err("已有分页不能更换模板；请创建新分页".into());
                }
            }
            if page.module == Module::Folder && page.folder.auto_organize {
                let already_authorized = current.cards.iter().any(|old_card| {
                    old_card.id == card.id
                        && old_card.pages.iter().any(|old| {
                            old.id == page.id
                                && old.module == Module::Folder
                                && old.folder.auto_organize
                                && old.folder.path == page.folder.path
                                && old.folder.subfolder == page.folder.subfolder
                        })
                });
                if !already_authorized {
                    return Err(mochi_i18n::text("desktop.agent.auto_organize_requires_ui").into());
                }
            }
        }
    }
    Ok(next)
}

/// 所有操作先在私有副本上应用；校验通过的最终布局由 UI 一次性保存。
pub fn batch(current: &DesktopConfig, args: &Value) -> Result<DesktopConfig, String> {
    if args["revision"] != snapshot(current)["revision"] {
        return Err("卡片已被修改，请重新读取后合并变更".into());
    }
    let operations = args["operations"]
        .as_array()
        .ok_or("operations 必须是数组")?;
    if operations.is_empty() || operations.len() > 64 {
        return Err("每批需要 1–64 个卡片操作".into());
    }
    if args.to_string().len() > crate::desktop_cards::MAX_CONFIG_BYTES {
        return Err("卡片批量参数过大".into());
    }
    let mut config = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let cards = config["cards"].as_array_mut().unwrap();
    for (index, operation) in operations.iter().enumerate() {
        let fields = operation.as_object().ok_or("卡片操作必须是对象")?;
        let allowed: &[&str] = match operation["op"].as_str() {
            Some("create") => &["op", "card"],
            Some("update") => &["op", "id", "changes"],
            Some("delete") => &["op", "id"],
            _ => return Err(format!("第 {} 项：未知卡片操作", index + 1)),
        };
        if fields.keys().any(|key| !allowed.contains(&key.as_str())) {
            return Err(format!("第 {} 项：包含未知卡片操作字段", index + 1));
        }
        match operation["op"].as_str() {
            Some("create") => {
                let card = operation.get("card").ok_or("create 缺少 card")?;
                let parsed: crate::desktop_cards::Card =
                    serde_json::from_value(card.clone()).map_err(|e| e.to_string())?;
                if cards.iter().any(|c| c["id"] == parsed.id) {
                    return Err(format!("第 {} 项：卡片 ID 已存在", index + 1));
                }
                cards.push(serde_json::to_value(parsed).map_err(|e| e.to_string())?);
            }
            Some("update" | "delete") => {
                let id = operation["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("缺少卡片 id")?;
                let position = cards
                    .iter()
                    .position(|c| c["id"] == id)
                    .ok_or_else(|| format!("第 {} 项：找不到卡片 {id}", index + 1))?;
                if operation["op"] == "delete" {
                    cards.remove(position);
                } else {
                    let changes = operation["changes"]
                        .as_object()
                        .ok_or("update 缺少 changes 对象")?;
                    if changes.is_empty() || changes.contains_key("id") {
                        return Err("changes 不能为空，也不能修改卡片 id".into());
                    }
                    merge_changes(&mut cards[position], &operation["changes"])?;
                }
            }
            _ => {
                return Err(format!(
                    "第 {} 项：未知卡片操作，只支持 create/update/delete",
                    index + 1
                ))
            }
        }
    }
    update(
        current,
        &json!({"revision":args["revision"],"config":config}),
    )
}

fn merge_changes(target: &mut Value, patch: &Value) -> Result<(), String> {
    if let (Some(object), Some(changes)) = (target.as_object_mut(), patch.as_object()) {
        for (key, value) in changes {
            let field = object
                .get_mut(key)
                .ok_or_else(|| format!("未知卡片字段：{key}"))?;
            merge_changes(field, value)?;
        }
    } else {
        *target = patch.clone();
    }
    Ok(())
}
pub fn definitions() -> Vec<AiToolDefinition> {
    let mut tools: Vec<AiToolDefinition> = serde_json::from_value(json!([
        {"type":"function","function":{"name":"desktop_cards_get","description":mochi_i18n::text("desktop.agent.get_description"),"parameters":{"type":"object","properties":{},"additionalProperties":false}}},
        {"type":"function","function":{"name":"desktop_cards_templates","description":mochi_i18n::text("desktop.agent.templates_description"),"parameters":{"type":"object","properties":{},"additionalProperties":false}}},
        {"type":"function","function":{"name":"desktop_cards_update","description":mochi_i18n::text("desktop.agent.update_description"),"parameters":{"type":"object","properties":{"revision":{"type":"string"},"config":{"type":"object","properties":{"version":{"type":"integer","enum":[1]},"cards":{"type":"array","maxItems":12,"items":{"type":"object"}}},"required":["version","cards"],"additionalProperties":false}},"required":["revision","config"],"additionalProperties":false}}}
    ])).expect("desktop tool schemas");
    tools.push(AiToolDefinition::function("desktop_cards_batch", mochi_i18n::text("desktop.agent.batch_description"), json!({
        "type":"object", "properties": {
            "revision":{"type":"string"},
            "operations":{"type":"array","minItems":1,"maxItems":64,"items":{"oneOf":[
                {"type":"object","properties":{"op":{"const":"create"},"card":{"type":"object"}},"required":["op","card"],"additionalProperties":false},
                {"type":"object","properties":{"op":{"const":"update"},"id":{"type":"string"},"changes":{"type":"object"}},"required":["op","id","changes"],"additionalProperties":false},
                {"type":"object","properties":{"op":{"const":"delete"},"id":{"type":"string"}},"required":["op","id"],"additionalProperties":false}
            ]}}
        },"required":["revision","operations"],"additionalProperties":false
    })));
    tools.push(AiToolDefinition::function("desktop_cards_scan", mochi_i18n::text("desktop.agent.scan_description"), json!({
        "type":"object", "properties": {
            "path":{"type":"string","minLength":1,"maxLength":1024,"description":mochi_i18n::text("desktop.agent.scan_path")},
            "limit":{"type":"integer","minimum":1,"maximum":500,"default":100}
        },"additionalProperties":false
    })));
    tools.push(AiToolDefinition::function(
        components::NAME,
        mochi_i18n::text("desktop.agent.components_description"),
        components::schema(),
    ));
    let geometry = templates::geometry_schema();
    tools[2].function.parameters["properties"]["config"]["properties"]["cards"]["items"] =
        geometry.clone();
    tools[3].function.parameters["properties"]["operations"]["items"]["oneOf"][0]["properties"]
        ["card"] = geometry.clone();
    tools[3].function.parameters["properties"]["operations"]["items"]["oneOf"][1]["properties"]
        ["changes"] = geometry;
    tools
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_geometry_batch_is_atomic_and_accepts_negative_monitor_positions() {
        let card = crate::desktop_cards::Card::new("Geometry", Module::Clock);
        let config = DesktopConfig {
            cards: vec![card.clone()],
            ..Default::default()
        };
        let next = batch(&config, &json!({"revision":snapshot(&config)["revision"],"operations":[
            {"op":"update","id":card.id,"changes":{"x":-600,"y":24,"width":320,"height":220,"appearance":{"opacity":0,"fontSize":96}}}
        ]})).unwrap();
        assert_eq!(
            (
                next.cards[0].x,
                next.cards[0].y,
                next.cards[0].width,
                next.cards[0].height
            ),
            (-600, 24, 320, 220)
        );
        assert_eq!(next.cards[0].appearance.opacity, 0);
        assert_eq!(next.cards[0].appearance.font_size, 96);
        for changes in [
            json!({"x":crate::desktop_cards::MAX_CARD_POSITION+1}),
            json!({"width":crate::desktop_cards::MIN_CARD_WIDTH-1}),
            json!({"height":crate::desktop_cards::MAX_CARD_HEIGHT+1}),
        ] {
            assert!(batch(
                &config,
                &json!({"revision":snapshot(&config)["revision"],"operations":[
                    {"op":"update","id":card.id,"changes":{"title":"Should not apply"}},
                    {"op":"update","id":card.id,"changes":changes}
                ]})
            )
            .is_err());
            assert_eq!(config.cards[0], card);
        }
    }
    #[test]
    fn layout_edits_preserve_confirmed_auto_organize_but_cannot_enable_file_moves() {
        let mut card = crate::desktop_cards::Card::new("Folder", Module::Folder);
        let mut config = DesktopConfig {
            cards: vec![card.clone()],
            ..Default::default()
        };
        let mut proposed = serde_json::to_value(&config).unwrap();
        proposed["cards"][0]["pages"][0]["folder"]["autoOrganize"] = json!(true);
        assert!(update(
            &config,
            &json!({"revision":snapshot(&config)["revision"],"config":proposed})
        )
        .is_err());
        card.pages[0].folder.auto_organize = true;
        config.cards[0] = card.clone();
        let next = batch(
            &config,
            &json!({"revision":snapshot(&config)["revision"],"operations":[
                {"op":"update","id":card.id,"changes":{"appearance":{"opacity":90}}}
            ]}),
        )
        .unwrap();
        assert!(next.cards[0].pages[0].folder.auto_organize);
        let mut moved = serde_json::to_value(&config).unwrap();
        moved["cards"][0]["pages"][0]["folder"]["path"] = json!(if cfg!(windows) {
            "C:/other-folder"
        } else {
            "/other-folder"
        });
        assert!(update(
            &config,
            &json!({"revision":snapshot(&config)["revision"],"config":moved})
        )
        .is_err());
        let mut new_folder = crate::desktop_cards::Card::new("New folder", Module::Folder);
        new_folder.pages[0].folder.auto_organize = true;
        assert!(batch(
            &config,
            &json!({"revision":snapshot(&config)["revision"],"operations":[
                {"op":"create","card":new_folder}
            ]})
        )
        .is_err());
    }
    #[test]
    fn desktop_batch_merges_fields_and_preserves_unrelated_cards() {
        let mut c = DesktopConfig::default();
        let a = crate::desktop_cards::Card::new("A", Module::Home);
        let b = crate::desktop_cards::Card::new("B", Module::Schedule);
        let new = crate::desktop_cards::Card::new("C", Module::Clock);
        c.cards = vec![a.clone(), b.clone()];
        let args = json!({"revision":snapshot(&c)["revision"],"operations":[
            {"op":"update","id":a.id,"changes":{"enabled":false,"appearance":{"opacity":70}}},
            {"op":"create","card":new}
        ]});
        let next = batch(&c, &args).unwrap();
        assert_eq!(next.cards.len(), 3);
        assert!(!next.cards[0].enabled);
        assert_eq!(next.cards[0].appearance.opacity, 70);
        assert_eq!(next.cards[0].appearance.font_size, a.appearance.font_size);
        assert_eq!(next.cards[1], b);
        assert!(batch(&next, &args).is_err());
        let deleted = batch(&next, &json!({"revision":snapshot(&next)["revision"],"operations":[{"op":"delete","id":a.id},{"op":"delete","id":new.id}]})).unwrap();
        assert_eq!(deleted.cards, vec![b]);
    }
    #[test]
    fn desktop_batch_invalid_later_operation_leaves_original_unchanged() {
        let mut c = DesktopConfig::default();
        c.cards.push(crate::desktop_cards::Card::default());
        let original = c.clone();
        let id = c.cards[0].id.clone();
        for bad in [
            json!({"op":"delete","id":"missing"}),
            json!({"op":"update","id":id,"changes":{"appearance":{"opacity":101}}}),
            json!({"op":"update","id":id,"changes":{"appearance":{"opactiy":70}}}),
            json!({"op":"create","card":c.cards[0]}),
        ] {
            assert!(batch(&c, &json!({"revision":snapshot(&c)["revision"],"operations":[{"op":"update","id":id,"changes":{"title":"Changed"}},bad]})).is_err());
            assert_eq!(c, original);
        }
        let mut pages = serde_json::to_value(&c.cards[0].pages).unwrap();
        pages[0]["module"] = json!("schedule");
        assert!(batch(&c, &json!({"revision":snapshot(&c)["revision"],"operations":[{"op":"update","id":id,"changes":{"pages":pages}}]})).is_err());
    }
    #[test]
    fn desktop_tools_respect_permission_and_seed_without_overwriting() {
        use super::super::ToolRegistry;
        use crate::ai::{
            agent_config::AgentConfigService,
            models::{AiToolCall, AiToolFunction},
            permission::AiPermissionService,
        };
        struct Host(std::path::PathBuf);
        impl ToolHost for Host {
            fn workspace_root(&self) -> &std::path::Path {
                &self.0
            }
            fn supports_desktop_cards(&self) -> bool {
                true
            }
            fn desktop_cards(&self, _: &str, _: &Value) -> ToolOutcome {
                Ok(json!({"called":true}))
            }
        }
        let root = crate::test_support::TempWorkspace::new("mochi-desktop-permission-");
        let permissions = Arc::new(AiPermissionService::new(&root));
        let mut actions = permissions.action_permissions();
        actions.set(AiToolAction::ModifySettings, false);
        permissions.set_action_permissions(actions);
        let registry = ToolRegistry::new(permissions)
            .with(Arc::new(DesktopToolExecutor(Arc::new(Host(root.clone())))));
        for name in ["desktop_cards_update", "desktop_cards_batch"] {
            let result = registry.execute(&AiToolCall {
                id: "desktop".into(),
                kind: "function".into(),
                function: AiToolFunction {
                    name: name.into(),
                    arguments: "{}".into(),
                },
            });
            assert_eq!(serde_json::from_str::<Value>(&result).unwrap()["ok"], false);
        }
        let service = AgentConfigService::new(&root);
        service.ensure_seeds().unwrap();
        assert!(service.load_skills().iter().any(|s| s.id == "桌面卡片"));
        let skill = service.root().join("Skills/桌面卡片/SKILL.md");
        std::fs::write(&skill, "user custom guide").unwrap();
        service.ensure_seeds().unwrap();
        assert_eq!(std::fs::read_to_string(skill).unwrap(), "user custom guide");
    }
    #[test]
    fn desktop_tools_reject_stale_revision_and_template_mutation() {
        let mut c = DesktopConfig::default();
        c.cards
            .push(crate::desktop_cards::Card::new("Test", Module::Home));
        let mut args = snapshot(&c);
        args["config"]["cards"][0]["appearance"]["opacity"] = 70.into();
        let changed = update(&c, &args).unwrap();
        assert_eq!(changed.cards[0].appearance.opacity, 70);
        assert!(update(&changed, &args).is_err());
        args["config"]["cards"][0]["pages"][0]["module"] =
            serde_json::to_value(Module::Inbox).unwrap();
        assert!(update(&c, &args).is_err());
    }
    #[test]
    fn desktop_appearance_roundtrip_and_validation() {
        let mut c = DesktopConfig::default();
        c.cards.push(crate::desktop_cards::Card::default());
        let mut old = serde_json::to_value(&c).unwrap();
        old["cards"][0]
            .as_object_mut()
            .unwrap()
            .remove("appearance");
        let restored: DesktopConfig = serde_json::from_value(old).unwrap();
        assert_eq!(restored.cards[0].appearance.opacity, 85);
        c.cards[0].appearance.opacity = 101;
        assert!(c.validate().is_err());
        c.cards[0].appearance.opacity = 85;
        c.cards[0].appearance.font_color = Some(0x1000000);
        assert!(c.validate().is_err());
    }
}
