//! `desktop_cards_components`：让 Agent 管理桌面卡片组件库，并把组件实例化成可写入画布的节点。
//!
//! 组件库是工作区内的独立文件，设计工作台只在“存为组件”时写入，因此这里直接读写，
//! 不经过卡片编辑器的草稿。插入卡片仍由 desktop_cards_batch 完成，保持一次保存一次校验。
use crate::desktop_cards::components::{builtin, Component, Library};
use serde_json::{json, Value};
use std::path::Path;

pub const NAME: &str = "desktop_cards_components";

/// 会写入组件库的操作需要修改设置的权限。
pub fn writes(args: &Value) -> bool {
    matches!(args["action"].as_str(), Some("save" | "delete" | "import"))
}

fn summary(component: &Component, is_builtin: bool) -> Value {
    let mut kinds: Vec<String> = component
        .nodes
        .iter()
        .map(|n| {
            serde_json::to_value(n.kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default()
        })
        .collect();
    kinds.dedup();
    json!({
        "id": component.id,
        "name": component.name,
        "description": component.description,
        "icon": component.icon,
        "builtin": is_builtin,
        "width": component.width,
        "height": component.height,
        "nodeCount": component.nodes.len(),
        "kinds": kinds,
    })
}

fn find(library: &Library, id: &str) -> Option<(Component, bool)> {
    builtin()
        .into_iter()
        .find(|c| c.id == id)
        .map(|c| (c, true))
        .or_else(|| {
            library
                .components
                .iter()
                .find(|c| c.id == id)
                .cloned()
                .map(|c| (c, false))
        })
}

pub fn call(root: &Path, args: &Value) -> Result<Value, String> {
    let error = |e: anyhow::Error| e.to_string();
    let mut library = Library::load(root).map_err(error)?;
    match args["action"].as_str() {
        Some("list") => Ok(json!({
            "components": builtin()
                .iter()
                .map(|c| summary(c, true))
                .chain(library.components.iter().map(|c| summary(c, false)))
                .collect::<Vec<_>>(),
            "path": crate::desktop_cards::components::COMPONENTS_FILE,
        })),
        Some("get") => {
            let id = args["id"].as_str().ok_or("缺少组件 id")?;
            let (component, is_builtin) = find(&library, id).ok_or("组件不存在")?;
            Ok(json!({"component": component, "builtin": is_builtin}))
        }
        Some("instantiate") => {
            let id = args["id"].as_str().ok_or("缺少组件 id")?;
            let (component, _) = find(&library, id).ok_or("组件不存在")?;
            let x = args["x"].as_u64().unwrap_or(0).min(10000) as u16;
            let y = args["y"].as_u64().unwrap_or(0).min(10000) as u16;
            Ok(json!({
                "nodes": component.instantiate(x, y),
                "hint": "把 nodes 追加到目标分页的 studio.nodes，再用 desktop_cards_batch 的 update 整体替换 pages 提交。",
            }))
        }
        Some("save") => {
            let raw = args.get("component").ok_or("缺少 component")?;
            let component: Component =
                serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
            if component.id.starts_with("builtin:") {
                return Err("内置组件只读；请使用新的 id 保存副本".into());
            }
            let id = component.id.clone();
            library.upsert(component).map_err(error)?;
            library.save(root).map_err(error)?;
            Ok(json!({"saved": id, "count": library.components.len()}))
        }
        Some("delete") => {
            let id = args["id"].as_str().ok_or("缺少组件 id")?;
            if !library.remove(id) {
                return Err("组件不存在或是只读的内置组件".into());
            }
            library.save(root).map_err(error)?;
            Ok(json!({"deleted": id, "count": library.components.len()}))
        }
        Some("export") => {
            let ids: Vec<String> = args["ids"]
                .as_array()
                .map(|ids| {
                    ids.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({"json": library.export_json(&ids).map_err(error)?}))
        }
        Some("import") => {
            let text = args["json"].as_str().ok_or("缺少 json")?;
            let added = library.merge_import(text).map_err(error)?;
            library.save(root).map_err(error)?;
            Ok(json!({"added": added, "count": library.components.len()}))
        }
        _ => Err("action 只支持 list/get/instantiate/save/delete/export/import".into()),
    }
}

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["list", "get", "instantiate", "save", "delete", "export", "import"]},
            "id": {"type": "string", "description": mochi_i18n::text("desktop.agent.components_id")},
            "x": {"type": "integer", "minimum": 0, "maximum": 10000},
            "y": {"type": "integer", "minimum": 0, "maximum": 10000},
            "component": {"type": "object", "description": mochi_i18n::text("desktop.agent.components_component")},
            "ids": {"type": "array", "items": {"type": "string"}, "maxItems": 200},
            "json": {"type": "string", "maxLength": 1048576}
        },
        "required": ["action"],
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_can_save_list_instantiate_and_delete_components() {
        let root = crate::test_support::TempWorkspace::new("mochi-agent-components-");
        let listed = call(&root, &json!({"action": "list"})).unwrap();
        assert!(listed["components"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["builtin"] == true));

        let saved = call(&root, &json!({"action": "save", "component": {
            "name": "项目进度",
            "nodes": [{"id": "n1", "kind": "data", "title": "项目", "target": "document",
                       "x": 0, "y": 0, "width": 10000, "height": 10000,
                       "data": {"module": "document", "sources": ["知识库/项目"], "display": "count"}}]
        }}))
        .unwrap();
        let id = saved["saved"].as_str().unwrap().to_owned();
        assert!(writes(&json!({"action": "save"})) && !writes(&json!({"action": "list"})));

        let placed = call(
            &root,
            &json!({"action": "instantiate", "id": id, "x": 1000, "y": 2000}),
        )
        .unwrap();
        let nodes = placed["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 1);
        assert_ne!(nodes[0]["id"], "n1", "实例化必须分配新的组件 ID");
        assert_eq!(nodes[0]["data"]["display"], "count");

        assert!(call(
            &root,
            &json!({"action": "delete", "id": "builtin:inbox-count"})
        )
        .is_err());
        let exported = call(&root, &json!({"action": "export"})).unwrap();
        let imported = call(
            &root,
            &json!({"action": "import", "json": exported["json"]}),
        )
        .unwrap();
        assert_eq!(imported["count"], 2);
        assert!(call(&root, &json!({"action": "delete", "id": id})).is_ok());
        assert!(call(&root, &json!({"action": "save", "component": {
            "name": "坏组件", "nodes": [{"id": "x", "kind": "data", "data": {"sources": ["../escape"]}}]
        }}))
        .is_err());
    }
}
