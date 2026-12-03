//! 随当前可执行文件发布的插件开发参考，不依赖工作区中的旧文档。
use serde_json::{json, Value};

const TOPICS: &[&str] = &[
    "overview", "workflow", "manifest", "views", "api", "tests", "example",
];
const EXAMPLES: &[&str] = &["reading-board", "task-board", "word-count"];

const OVERVIEW: &str = "Inkcove插件支持交互视图、持久存储、命令和事件，使用 CommonJS main.js 和 inkcove API。\n\
交互界面通过 inkcove.ui.registerView 的 render/onAction 实现，表单、按钮、列表、表格与标签页均可用。\n\
业务数据通过 inkcove.storage.get/set 持久保存；视图 setState 用于临时输入和筛选状态。重载后仍需的数据必须写入 storage。\n\
用户要求可交互插件时，沿用已接受的功能目标完成插件，不自行改成 v2 静态说明、文档演示或多维表格。\n\
先用 workspace_get_state 确认路径，必要时用 folder_create 创建父目录；scaffold 目标须为空目录。已有工程先读取再修改。\n\
创建工程的 plugins_manage 参数：{\"action\":\"scaffold\",\"data\":{\"path\":\"<查询后确定的工程绝对路径>\",\"template\":\"view\",\"id\":\"author.plugin-name\",\"name\":\"插件名称\"}}。\n\
查询控件用 guide data.topic=views，查询 API 用 api，完整工程示例用 example（data.example=reading-board/task-board/word-count）。\n\
代码插件完成后 validate、doctor，再 test。status=completed 只是后台任务结束；测试必须 result.passed=true 且实际用例通过。纯声明式主题或静态展示通过清单校验和实际加载验收。\n\
测新增、修改、删除、空输入、核心业务动作及 reload 后数据仍在；运行日志有错误时继续修复。\n\
安装使用 install path=工程目录；用户要求运行时按当前权限使用 develop 或 trust，然后检查 runtime/logs。\n\
旧工作区文档和历史回复可能只描述 v2；本工具返回的是当前安装版本支持的 API。v2 仍可用于用户明确要求的静态展示。";

pub(super) fn guide(topic: &str, example: Option<&str>) -> Result<Value, String> {
    let content = match topic {
        "overview" => OVERVIEW,
        "workflow" => crate::ai::agent_config::skill_catalog::PLUGIN_GUIDE,
        "manifest" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugins/docs/03-manifest.md")),
        "views" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugins/docs/06-ui-and-views.md")),
        "api" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugins/docs/04-api-reference.md")),
        "tests" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugins/docs/16-sdk-and-publishing.md")),
        "example" => "以下工程来自当前版本随包示例。修改清单 id 时同步修改命令 ID；数据使用插件自己的 storage。",
        _ => return Err(format!("未知插件参考主题 {topic}；可用：{}", TOPICS.join(", "))),
    };
    let mut result = json!({
        "source": "installed-host",
        "hostVersion": crate::plugins::HOST_VERSION,
        "apiVersion": crate::plugins::api::API_VERSION,
        "recommendedManifestVersion": 3,
        "supportedManifestVersions": [2, 3],
        "capabilities": {
            "interactiveViews": true,
            "persistentPluginStorage": true,
            "commands": true,
            "eventsAndHooks": true,
            "headlessTests": true
        },
        "topic": topic,
        "content": content,
        "topics": TOPICS,
        "examples": EXAMPLES
    });
    if topic == "example" {
        let name = example.unwrap_or("reading-board");
        let (manifest, code) = match name {
            "reading-board" => (
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../plugins/examples/reading-board/manifest.json"
                )),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../plugins/examples/reading-board/main.js"
                )),
            ),
            "task-board" => (
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../plugins/examples/task-board/manifest.json"
                )),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../plugins/examples/task-board/main.js"
                )),
            ),
            "word-count" => (
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../plugins/examples/word-count/manifest.json"
                )),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../plugins/examples/word-count/main.js"
                )),
            ),
            _ => {
                return Err(format!(
                    "未知插件示例 {name}；可用：{}",
                    EXAMPLES.join(", ")
                ))
            }
        };
        let mut files = vec![
            json!({"path":"manifest.json","content":manifest}),
            json!({"path":"main.js","content":code}),
        ];
        if name == "word-count" {
            files.push(json!({"path":"lib/count.js","content":include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugins/examples/word-count/lib/count.js"))}));
        }
        result["example"] = json!(name);
        result["files"] = json!(files);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_guide_exposes_current_interaction_and_storage_without_workspace_documents() {
        let result = guide("overview", None).unwrap();
        assert_eq!(result["recommendedManifestVersion"], 3);
        assert_eq!(result["capabilities"]["persistentPluginStorage"], true);
        assert!(result["content"]
            .as_str()
            .unwrap()
            .contains("result.passed=true"));
        for topic in TOPICS {
            assert!(guide(topic, None).is_ok(), "{topic}");
        }
        let tests = guide("tests", None).unwrap();
        for contract in ["viewAction", "reload", "passed"] {
            assert!(tests["content"].as_str().unwrap().contains(contract));
        }
        assert!(guide("missing", None).unwrap_err().contains("views"));
    }
    #[test]
    fn bundled_examples_include_valid_manifests_and_local_modules() {
        for example in EXAMPLES {
            let result = guide("example", Some(example)).unwrap();
            let files = result["files"].as_array().unwrap();
            let manifest: crate::plugins::Manifest =
                serde_json::from_str(files[0]["content"].as_str().unwrap()).unwrap();
            crate::plugins::validate(&manifest).unwrap();
            assert_eq!(manifest.manifest_version, 3);
            assert!(files.iter().any(|file| file["path"] == "main.js"));
        }
        assert_eq!(
            guide("example", Some("word-count")).unwrap()["files"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(guide("example", Some("../private")).is_err());
    }
}
