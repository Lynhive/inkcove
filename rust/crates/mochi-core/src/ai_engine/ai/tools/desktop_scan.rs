//! 仅提供文件夹分类建议；本模块不包含任何写入或移动操作。
use super::ToolOutcome;
use crate::{
    ai::permission::{AiPermissionService, AiToolAction},
    desktop_cards::{folder, Module},
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

pub(super) fn scan(args: &Value, workspace: &Path) -> ToolOutcome {
    let fields = args
        .as_object()
        .ok_or_else(|| error("desktop.agent.scan_invalid_args"))?;
    if fields
        .keys()
        .any(|key| !matches!(key.as_str(), "path" | "limit"))
    {
        return Err(error("desktop.agent.scan_invalid_args"));
    }
    let path = requested_path(args)?;
    let limit = match args.get("limit") {
        Some(value) => value
            .as_u64()
            .filter(|limit| (1..=500).contains(limit))
            .ok_or_else(|| error("desktop.agent.scan_invalid_limit"))?
            as usize,
        None => 100,
    };
    let mut page = Module::Folder.default_page();
    page.folder.path = path.clone();
    page.folder.group_by_type = true;
    page.folder.auto_organize = false;
    page.presentation.show_extensions = true;
    page.presentation.show_modified = true;
    page.limit = 0;
    // Reuse the mapper's local-directory, ancestor/reparse and network restrictions.
    let current = folder::current_config(&page.folder).map_err(|e| e.to_string())?;
    let permissions = AiPermissionService::new(workspace);
    permissions
        .assert_tool_action_allowed(AiToolAction::ReadFile, Some(&current.path))
        .map_err(|e| e.message)?;
    let scanned =
        folder::snapshot_with_scan(&page, folder::MAX_FOLDER_ENTRIES, folder::MAX_FOLDER_ROWS)
            .map_err(|e| e.to_string())?;
    let read_error_marker =
        mochi_i18n::message("desktop.provider.read_failed", &[("error", String::new())]);
    let read_error_prefix = read_error_marker.as_str();
    let read_error =
        !read_error_prefix.is_empty() && scanned.snapshot.subtitle.contains(read_error_prefix);
    let rows: Vec<_> = scanned
        .snapshot
        .rows
        .into_iter()
        .filter(|row| permissions.is_path_visible(&row.meta.path))
        .take(limit)
        .collect();
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let items: Vec<_> = rows
        .iter()
        .map(|row| {
            let name = Path::new(&row.meta.path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| row.title.clone());
            let group: String = crate::text_util::truncate_chars(
                &(row.meta.group),
                folder::MAX_FOLDER_STACK_NAME_CHARS,
            )
            .to_owned();
            groups.entry(group.clone()).or_default().push(name.clone());
            json!({"name":name,"path":row.meta.path,"directory":row.meta.directory,
            "category":group,"detail":row.detail})
        })
        .collect();
    let categories: Vec<_> = groups
        .iter()
        .map(|(name, items)| json!({"name":name,"count":items.len()}))
        .collect();
    let stacks: Vec<_> = groups
        .iter()
        .filter(|(name, _)| !name.trim().is_empty())
        .take(folder::MAX_FOLDER_STACKS)
        .map(|(name, items)| json!({"name":name,"items":items}))
        .collect();
    Ok(json!({
        "path":current.path,"readOnly":true,"filesMoved":false,
        "items":items,"categories":categories,"entriesInspected":scanned.entries_scanned,
        "returnedCount":rows.len(),"complete":false,"readError":read_error,
        "limits":{"entries":folder::MAX_FOLDER_ENTRIES,"rows":limit,"depth":1},
        "notice":mochi_i18n::text("desktop.agent.scan_notice"),
        "displaySuggestion":{"folder":{"path":path,"groupByType":true,"autoOrganize":false,"stacks":stacks}},
        "fileMovePlan":null,"nextStep":mochi_i18n::text("desktop.agent.scan_next_step")
    }))
}

fn error(key: &str) -> String {
    mochi_i18n::text(key).into()
}

pub(super) fn requested_path(args: &Value) -> Result<String, String> {
    if let Some(value) = args.get("path") {
        return value
            .as_str()
            .filter(|path| !path.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| error("desktop.agent.scan_missing_path"));
    }
    crate::desktop_cards::display::desktop_path()
        .map(|path| path.to_string_lossy().into_owned())
        .ok_or_else(|| error("desktop.agent.scan_missing_path"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_mock_folder_is_read_only_one_level_and_filters_invisible_entries() {
        struct TempScan(crate::test_support::TempWorkspace);

        let root = TempScan(crate::test_support::TempWorkspace::new(
            "mochi-desktop-scan-mock-",
        ));
        let mapped = root.0.join("mapped");
        std::fs::create_dir(&mapped).unwrap();
        let visible = mapped.join("visible.txt");
        let private = mapped.join("private.txt");
        let hidden = mapped.join(".hidden.txt");
        for path in [&visible, &private, &hidden] {
            std::fs::write(path, b"source stays in place").unwrap();
        }
        let nested = mapped.join("nested");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(nested.join("child.txt"), b"do not recurse").unwrap();
        let sensitive = mapped.join(".mochi");
        std::fs::create_dir(&sensitive).unwrap();
        std::fs::write(sensitive.join("secret.txt"), b"do not return").unwrap();
        AiPermissionService::new(&root.0)
            .set_folder_permission(
                &private.to_string_lossy(),
                crate::ai::permission::AiPermissionLevel::Invisible,
            )
            .unwrap();
        let result = scan(
            &json!({"path":mapped.to_string_lossy(),"limit":100}),
            &root.0,
        )
        .unwrap();
        assert_eq!(result["readOnly"], true);
        assert_eq!(result["filesMoved"], false);
        assert_eq!(result["returnedCount"], 2);
        assert_eq!(result["displaySuggestion"]["folder"]["autoOrganize"], false);
        let items = result["items"].as_array().unwrap();
        assert!(items.iter().any(|item| item["name"] == "visible.txt"));
        assert!(items.iter().any(|item| item["name"] == "nested"));
        for name in ["private.txt", ".hidden.txt", ".mochi", "child.txt"] {
            assert!(!items.iter().any(|item| item["name"] == name));
        }
        assert_eq!(std::fs::read(&visible).unwrap(), b"source stays in place");
        assert!(private.is_file() && hidden.is_file());
        assert!(nested.join("child.txt").is_file());
        assert_eq!(std::fs::read_dir(&mapped).unwrap().count(), 5);
    }

    #[test]
    fn scan_requires_a_path_and_bounded_parameters_before_touching_disk() {
        for args in [
            json!({"path":""}),
            json!({"path":"x","limit":0}),
            json!({"path":"x","limit":501}),
            json!({"path":"x","limit":1.5}),
            json!({"path":"x","move":true}),
        ] {
            assert!(scan(&args, Path::new("unused")).is_err());
        }
    }
}
