//! 内置能力元数据。正文只经 skill_load 返回。
use super::SkillDefinition;

pub(crate) const DOCUMENT_EDIT_GUIDANCE: &str = "# 文档局部与批量编辑\n\
- 先用 current_document_get 或 file_read 读取目标源码；用户给了具体路径就显式传 path，不用搜索摘要或估算行号代替原文。\n\
- 读取结果的 startLine/endLine 是准确闭区间，lineCount 是返回范围的行数，totalLines 是全文总行数（含空行）。整篇编辑直接使用读取返回的范围；局部定位可传 includeLineNumbers=true 查看 numberedContent，或传 startLine/endLine 读取精确片段。\n\
- 同一文档有多处按行修改时，用一次 document_range_propose_edit 的 edits 数组提交；每项提供 startLine、endLine、replacement，并提供 oldText 或读取结果 originalHash 至少一项，所有范围来自同一次读取且互不重叠。保留无关正文与格式，不逐个标题拆成几十次调用。\n\
- 批量精确子串替换用 replacements 数组：先全文读取并传入本次返回的全文 originalHash，每项提供精确 oldText 和 replacement，可用 expectedOccurrences 指定预期命中数（默认 1）。工具会在同一快照上验证全部命中并拒绝重叠，未命中或哈希过期时不会提交。大范围替换优先使用此方式，避免重抄全文或猜行号。\n\
- 范围模式的 oldText 必须逐字复制读取结果的 content（不含 numberedContent 行号前缀）；也可只传对应范围 originalHash，或同时传两者交叉校验。哈希只使用同一次读取返回的值。校验失败后依据错误修正参数：用短片段校准 oldText，或用正确范围/全文哈希；不要反复重读和重抄全文，也不要原样重试或改用覆盖工具绕过校验。\n\
- 不要向真实文档写入 test、占位内容或临时试写来验证工具。工具失败后修正参数并完成用户原本要求的实际修改；若无法完成，如实说明失败，不伪造或猜测正文。\n\
- 写入工具成功返回 backup id 后保留该 id。若发现错误，先调用 document_backup_list 查看该文档的备份，再用 document_backup_restore 传入实际返回的 backup id 和当前文档哈希恢复；只用工具实际返回的 ID/哈希，不编造占位内容。\n\
- 自动执行由宿主按当前设置与路径权限决定，已授权的普通修改直接执行，不再提前询问。不要自行更改自动执行设置或调用内部批准接口。\n\
- 以工具实际状态为准：applied 才表示已写入；pending 才需要用户批准。ok=true 只表示工具请求成功，不代表待批准提案已经执行。失败时明确报告实际成功、失败与未执行范围，不声称全部完成。\n\
- .mc 表格样式与插图：表格本体保持标准 Markdown 管道格式；需要三线表、仅横线、仅外框、无框线或自定义框线时，在表格正上方紧邻一行添加 `<!-- mochi-table v=\"1\" borders=\"three-line|horizontal|vertical|outer|header-only|none|top,bottom,left,right,header,inner-h,inner-v\" -->`，修改时保留其他未知扩展属性与 `<!-- mochi-* ... -->` 注释；单元格内可直接写 `![alt](src)` 或 `<img src=\"...\" width=\"...\">` 渲染图片。";

/// 互动页面的编写约定；与 mochi-app `ui::interactive` 的支持范围保持一致。
const INTERACTIVE_GUIDE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/interactive-html-guide.md"
));
/// 插件创作 Skill：插件宿主测试校验它覆盖了每个钩子点与权限。
pub const PLUGIN_GUIDE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/plugin-development-guide.md"
));

struct BundledSkillSpec {
    id: &'static str,
    name_en: &'static str,
    desc_zh: &'static str,
    desc_en: &'static str,
    prefixes: &'static [&'static str],
    body: &'static str,
}

pub fn bundled_skills() -> Vec<SkillDefinition> {
    let groups: &[BundledSkillSpec] = &[
        BundledSkillSpec {
            id: "工作区文件",
            name_en: "Workspace Files",
            desc_zh: "查找、读取、创建、移动和删除工作区文件与文件夹",
            desc_en: "Search, read, create, move, and delete workspace files and folders",
            prefixes: &["file_", "folder_", "content_search", "path_rename", "image_inspect"],
            body: "先查询目标并读取当前内容。使用文件工具处理普通文件；局部文档修改使用文档编辑能力，多维表格和画布使用各自的工具。删除前明确目标，不扩大用户要求的范围。",
        },
        BundledSkillSpec {
            id: "知识库",
            name_en: "Knowledge Bases",
            desc_zh: "列出、创建和切换知识库",
            desc_en: "List, create, and switch knowledge bases",
            prefixes: &["kb_"],
            body: "先 kb_list 获取知识库名称与路径，再按用户目标创建或切换。",
        },
        BundledSkillSpec {
            id: "文档编辑",
            name_en: "Document Editing",
            desc_zh: "编辑文档片段、恢复文档备份、创建子文档、导出文档",
            desc_en: "Edit document ranges, restore backups, create sub-documents, and export notes",
            prefixes: &["document_range_", "document_backup_", "document_stream_edit", "subdocument_", "document_export", "file_read"],
            body: "设置开启 ai.streamingEdits.enabled 后，可加载 document_stream_edit 参考，用 get/begin/append/replace/commit/cancel 按区块分段预览并提交一次可撤销修改。局部与批量修改遵循当前工具契约。子文档使用 subdocument_create；导出使用 document_export，并回报实际返回的文件路径。",
        },
        BundledSkillSpec {
            id: "评论与批注",
            name_en: "Comments & Annotations",
            desc_zh: "读取和管理文档评论、回复、解决状态与 PDF 批注",
            desc_en: "Read and manage document comments, replies, resolved states, and PDF annotations",
            prefixes: &["comment_", "annotation_", "comments_manage", "annotations_manage"],
            body: "通过 comment_list 和 annotation_list 读取已有内容。管理评论与批注前，继续加载 console-api.md 获取参数契约。",
        },
        BundledSkillSpec {
            id: "版本历史",
            name_en: "Version History",
            desc_zh: "查询 Git 历史、比较差异、提交和恢复文件",
            desc_en: "Inspect Git history, diff versions, commit changes, and restore files",
            prefixes: &["git_"],
            body: "恢复或提交前先查看历史和差异，确认准确的文件与版本；只处理用户指定范围。提交成功以返回的提交 ID 为准。",
        },
        BundledSkillSpec {
            id: "长期记忆",
            name_en: "Long-Term Memory",
            desc_zh: "搜索和保存用户明确表达的长期偏好",
            desc_en: "Search and save long-term preferences explicitly shared by the user",
            prefixes: &["memory_"],
            body: "先搜索已有记忆以避免重复。仅保存用户明确表达的稳定信息，不保存凭据或推断敏感信息；遵循当前自动记忆开关，未成功写入不声称已记住。",
        },
        BundledSkillSpec {
            id: "脚本执行",
            name_en: "Script Execution",
            desc_zh: "查询脚本运行环境并执行自动化脚本或命令",
            desc_en: "Inspect script environments and run automation scripts or shell commands",
            prefixes: &["script_", "shell_"],
            body: crate::script::GUIDE,
        },
        BundledSkillSpec {
            id: "联网研究规范",
            name_en: "Web Research",
            desc_zh: "联网搜索、核验网页来源和整理引用",
            desc_en: "Search the web, verify sources, and organize citations",
            prefixes: &["web_search", "http_request"],
            body: "先搜索候选来源，再读取关键页面核验。区分来源事实与推断，回答中给出支持结论的链接。网络与命令权限由工具执行层检查。",
        },
        BundledSkillSpec {
            id: "日程规划规范",
            name_en: "Schedule & Planning",
            desc_zh: "查看和管理日程待办：日程、时间块、任务、目标、愿望、重复安排与项目",
            desc_en: "View and manage events, time blocks, tasks, goals, routines, and projects",
            prefixes: &["agenda_"],
            body: "使用 agenda_list / agenda_get 按需取得记录和稳定 ID；列表的 hasMore 为 true 时还有下一页。根据日程变更规范用 agenda_batch 提交，给任务排时间用 agenda_plan_day。时间过去、时间块执行、任务全部完成都不会自动推进上层状态。完成或删除任务返回 futureBlocks 时询问是否取消，默认保留。",
        },
        BundledSkillSpec {
            id: "日程总结与证据",
            name_en: "Schedule Reports & Evidence",
            desc_zh: "查询今天写过哪些文档、今日待办，以及基于完整日期范围事实生成日报、周报、月报",
            desc_en: "Query recent document activity and agenda evidence to generate daily, weekly, or monthly reports",
            prefixes: &["activity_range", "agenda_report_", "agenda_overview", "agenda_list", "agenda_get", "file_read"],
            body: super::super::tools::agenda_document_tools::GUIDE,
        },
        BundledSkillSpec {
            id: "日报格式",
            name_en: "Daily Report Formatting",
            desc_zh: "基于实际文档活动、事项、排期与项目目标证据整理日报、周报、月报，尊重用户已有格式",
            desc_en: "Compose daily, weekly, and monthly summaries grounded in real activity while respecting existing formats",
            prefixes: &["activity_range", "agenda_report_", "current_document_get", "file_read", "content_search"],
            body: super::super::tools::agenda_document_tools::GUIDE,
        },
        BundledSkillSpec {
            id: "日程文档关联",
            name_en: "Schedule–Document Links",
            desc_zh: "读取文档与事项关联；先提出具体匹配建议并询问，获得授权后批量挂载或解除关联",
            desc_en: "Inspect and manage links between documents and schedule items with explicit user confirmation",
            prefixes: &["agenda_document_links", "agenda_report_context", "activity_range", "agenda_list", "agenda_get", "file_read"],
            body: super::super::tools::agenda_document_tools::GUIDE,
        },
        BundledSkillSpec {
            id: "多维表格",
            name_en: "Multidimensional Tables",
            desc_zh: "读取表结构、查询记录、创建与修改表格记录",
            desc_en: "Inspect schemas, query records, and create or update multidimensional table rows",
            prefixes: &["base_get_", "base_query_", "base_create_", "base_update_", "base_manage"],
            body: "先用 base_get_schema 获取稳定表、字段和选项 ID，再查询记录。新增两条及以上记录必须一次 base_create_records，提供稳定唯一 recordId；不要用单条工具逐条试写。",
        },
        BundledSkillSpec {
            id: "多维表格自动化",
            name_en: "Table Automations",
            desc_zh: "编写、预览和单次运行多维表格自动化规则",
            desc_en: "Author, preview, and run multidimensional table automation rules",
            prefixes: &["base_automation_"],
            body: super::super::tools::base_automation_tools::GUIDE,
        },
        BundledSkillSpec {
            id: "画布",
            name_en: "Infinite Canvas",
            desc_zh: "读取画布、添加和移动对象卡片、绘图与写字",
            desc_en: "Read canvases, place or move reference cards, sketch strokes, and add text",
            prefixes: &["canvas_"],
            body: "先 canvas_get 读取当前内容与 revision，避让已有对象。绘图用 canvas_draw 的平滑路径与 texts，一次提交完整作品，不用脚本覆盖画布。保留无关对象，成功后再报告结果。",
        },
        BundledSkillSpec {
            id: "工作流",
            name_en: "Workflows",
            desc_zh: "读取、修改、批量管理和运行工作流及定时任务",
            desc_en: "Inspect, edit, manage, and run automation workflows and scheduled jobs",
            prefixes: &["workflow_"],
            body: super::super::tools::workflow_tools::GUIDE,
        },
        BundledSkillSpec {
            id: "桌面卡片",
            name_en: "Desktop Cards",
            desc_zh: "获取、修改与批量管理桌面卡片和页面配置",
            desc_en: "Read, edit, and manage Windows desktop cards and layout pages",
            prefixes: &["desktop_cards_"],
            body: super::super::tools::desktop_tools::GUIDE,
        },
        BundledSkillSpec {
            id: "Inkcove产品知识",
            name_en: "Inkcove Product Knowledge",
            desc_zh: "查询Inkcove个人工作台的全部显性与隐藏功能（文档三视图导图/演示、文件夹即多维表格、桌面卡片/文件格子/Everything、互动演示、工作流、图像OCR、四合一时光机、加密同步、MCP、浏览器扩展、外部CLI/IDE日志、试卷、番茄钟、快捷键与数据格式等）",
            desc_en: "Look up built-in Inkcove features, entry points, shortcuts, and file formats via inkcove_docs",
            prefixes: &["inkcove_docs"],
            body: "先用 inkcove_docs 查询对应主题或目录，以实际说明和工具结果回答。遇到用户询问隐藏能力或希望立即体验时，先准确说明入口与玩法，需要直接代为打开、创建或修改设置时继续按需加载对应执行 Skill。",
        },
        BundledSkillSpec {
            id: "Inkcove设置控制",
            name_en: "Inkcove Settings",
            desc_zh: "查询、修改、重置应用设置及打开设置界面",
            desc_en: "Query, update, or reset application settings and open the settings panel",
            prefixes: &["settings_"],
            body: "先 settings_list / settings_get 获取准确键名和取值，再更新指定设置；修改后回读验证。",
        },
        BundledSkillSpec {
            id: "互动演示",
            name_en: "Interactive Demos",
            desc_zh: "按文档上下文生成简洁的 HTML 演示：直接嵌入 .mc 文档或 AI 对话，也可保存独立文件",
            desc_en: "Generate interactive HTML demos embedded in notes/AI replies or saved as standalone files",
            prefixes: &["file_write", "file_read", "folder_list", "current_document_get", "document_range_propose_edit"],
            body: INTERACTIVE_GUIDE,
        },
        BundledSkillSpec {
            id: "插件创作",
            name_en: "Plugin Authoring",
            desc_zh: "创建可交互、可保存数据的插件，完成实现、调试与验证",
            desc_en: "Build, debug, and verify interactive Inkcove plugins with persistent storage",
            prefixes: &["file_read", "file_write", "folder_list", "folder_create", "inkcove_docs", "plugins_manage"],
            body: PLUGIN_GUIDE,
        },
        BundledSkillSpec {
            id: "控制台导航",
            name_en: "Workspace Navigation",
            desc_zh: "查看页面和标签、切换模块/工作区、分屏和定位日历",
            desc_en: "Inspect tabs and views, switch workspaces/modules, manage splits, and navigate calendar",
            prefixes: &["console_", "calendar_navigate"],
            body: "先读取 console_state；具体操作先加载 console-api.md。",
        },
        BundledSkillSpec {
            id: "收集与内容管理",
            name_en: "Inbox & Collections",
            desc_zh: "管理收集箱、收藏、最近文档、未读与模板分组",
            desc_en: "Manage Inbox items, favorites, recent files, unread markers, and template groups",
            prefixes: &["inbox_manage", "favorites_manage", "recent_manage", "unread_manage", "templates_manage"],
            body: "先加载 console-api.md，再读取目标模块；批量变更检查逐项结果。",
        },
        BundledSkillSpec {
            id: "AI配置与会话",
            name_en: "AI Config & Sessions",
            desc_zh: "管理会话、Agent/Skills/MCP 定义、工具分配及安装包更新差异",
            desc_en: "Manage AI sessions, Agent/Skill/MCP definitions, tool assignments, and config diffs",
            prefixes: &["ai_sessions_manage", "agent_definitions_manage"],
            body: "先加载 console-api.md。更新定义先读取正文和差异，保留用户自定义内容与菜单依赖。",
        },
        BundledSkillSpec {
            id: "学习与专注",
            name_en: "Study & Focus",
            desc_zh: "读取和编辑试卷，答题并查看评分",
            desc_en: "Read and edit quizzes, submit answers, and inspect scores",
            prefixes: &["exam_manage"],
            body: "先加载 console-api.md。答题使用真实题目 ID，提交后读取评分。",
        },
        BundledSkillSpec {
            id: "番茄钟",
            name_en: "Pomodoro",
            desc_zh: "查询和控制番茄钟，查看计时历史",
            desc_en: "Inspect and control the Pomodoro timer and review timer history",
            prefixes: &["pomodoro_manage"],
            body: "先加载 console-api.md。计时操作使用应用的同一状态，操作后回读。",
        },
        BundledSkillSpec {
            id: "系统管理",
            name_en: "System Management",
            desc_zh: "管理插件、市场、映射目录、工作区导入导出、Git同步和应用更新",
            desc_en: "Manage plugins, marketplace installs, mapped folders, workspace transfer, sync, and updates",
            prefixes: &["plugins_manage", "marketplace_manage", "mapped_folders_manage", "workspace_transfer", "sync_manage", "updates_manage"],
            body: "先加载 console-api.md。后台任务返回 ID 后继续查询状态，仅 completed 表示已完成。",
        },
        BundledSkillSpec {
            id: "通知与首页",
            name_en: "Notifications & Home",
            desc_zh: "查询通知、标记已读、清理通知和读取首页统计",
            desc_en: "Query or clear notifications and inspect Home dashboard statistics",
            prefixes: &["notifications_manage", "home_stats"],
            body: "先加载 console-api.md，再查询实际数据。",
        },
    ];
    let mut skills: Vec<SkillDefinition> = groups
        .iter()
        .map(|spec| SkillDefinition {
            id: spec.id.into(),
            name: mochi_i18n::pick(spec.id, spec.name_en).into(),
            description: Some(mochi_i18n::pick(spec.desc_zh, spec.desc_en).into()),
            aliases: match spec.id {
                "Inkcove产品知识" => vec![spec.name_en.into(), "墨池产品知识".into()],
                "Inkcove设置控制" => vec![spec.name_en.into(), "墨池设置控制".into()],
                _ => vec![spec.name_en.into()],
            },
            tools: super::super::tools::definitions::names()
                .into_iter()
                .filter(|name| {
                    *name != "agenda_apply_change"
                        && spec.prefixes.iter().any(|prefix| name.starts_with(prefix))
                })
                .map(str::to_owned)
                .collect(),
            mcps: vec![],
            body: if spec.id == "日程规划规范" {
                format!(
                    "{}\n\n{}",
                    spec.body,
                    super::super::tools::agenda_tools::INTENT_GUIDANCE
                )
            } else {
                spec.body.into()
            },
            source_path: String::new(),
        })
        .collect();
    let (data, body) =
        super::parse_frontmatter(super::super::tools::desktop_tools::quick_create_guide());
    skills.push(SkillDefinition {
        id: "桌面卡片快速创建".into(),
        name: mochi_i18n::text("desktop.agent.skill_name").into(),
        description: Some(mochi_i18n::text("desktop.agent.skill_description").into()),
        aliases: super::fm_array(&data, "aliases"),
        tools: super::super::tools::desktop_tools::definitions()
            .into_iter()
            .map(|tool| tool.function.name)
            .collect(),
        mcps: vec![],
        body: body.trim().into(),
        source_path: String::new(),
    });
    skills
}

pub fn document(skill: &SkillDefinition) -> String {
    format!(
        "---\nname: {}\ndescription: {}\ntools: [{}]\n---\n\n{}\n",
        skill.name,
        skill.description.as_deref().unwrap_or(""),
        skill.tools.join(", "),
        skill.body
    )
}

/// 从随可执行文件编译的参考文档中选取工具章节，不修改工作区中的指令文件。
pub fn console_reference(tools: &[String]) -> Option<String> {
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/console-skills/references/console-api.md"
    ))
    .replace("\r\n", "\n");
    let mut parts = source.split("\n## ");
    let header = parts.next().unwrap_or_default();
    let sections = parts
        .filter(|part| {
            tools
                .iter()
                .any(|name| part.lines().next() == Some(name.as_str()))
        })
        .collect::<Vec<_>>();
    (!sections.is_empty()).then(|| format!("{header}\n## {}", sections.join("\n## ")))
}

#[cfg(test)]
mod tests {
    #[test]
    fn skill_names_and_plugin_introduction_start_with_their_purpose() {
        let prefix = regex::Regex::new(r"(?i)^(?:v\d|\d+\.\d)").unwrap();
        for skill in super::bundled_skills() {
            assert!(!prefix.is_match(skill.name.trim()), "{}", skill.name);
        }
        let plugin = super::bundled_skills()
            .into_iter()
            .find(|skill| skill.id == "插件创作")
            .unwrap();
        assert_eq!(plugin.name, "插件创作");
        assert_eq!(plugin.body.lines().next(), Some("# 插件创作"));
        assert!(plugin
            .description
            .as_deref()
            .unwrap()
            .starts_with("创建可交互"));
    }
    #[test]
    fn desktop_creation_is_discoverable_and_keeps_instructions_progressive() {
        let skills = super::bundled_skills();
        let desktop = skills
            .iter()
            .find(|skill| skill.id == "桌面卡片快速创建")
            .unwrap();
        assert!(desktop
            .tools
            .iter()
            .any(|tool| tool == "desktop_cards_scan"));
        assert!(desktop
            .tools
            .iter()
            .any(|tool| tool == "desktop_cards_batch"));
        assert!(desktop.body.contains("autoOrganize=false"));
        assert!(desktop.body.contains("workAreaPx"));
        assert!(desktop.body.contains("width/height"));
        assert!(desktop.description.as_deref().unwrap().contains("桌面"));
        assert!(!desktop.description.as_deref().unwrap().contains("0xe9edf1"));
    }
    #[test]
    fn interactive_demo_skill_requires_the_runtime_marker() {
        let skills = super::bundled_skills();
        let skill = skills.iter().find(|skill| skill.id == "互动演示").unwrap();
        assert!(skill.tools.iter().any(|tool| tool == "file_write"));
        assert!(skill
            .body
            .contains("<meta name=\"mochi-interactive\" content=\"1\">"));
        assert!(skill.body.contains("200 毫秒"));
        assert!(skill
            .tools
            .iter()
            .any(|tool| tool == "current_document_get"));
        assert!(skill
            .tools
            .iter()
            .any(|tool| tool == "document_range_propose_edit"));
        assert!(skill.body.contains("相邻上下文"));
        assert!(skill.body.contains("最多一句"));
        assert!(skill.body.contains("已有演示只修改对应块"));
    }
    #[test]
    fn every_console_action_has_a_scoped_reference() {
        for (name, _, actions) in crate::ai::tools::console_tools::SPECS {
            let guide = super::console_reference(&[name.to_string()]).unwrap();
            assert!(guide.contains(&format!("## {name}\n")));
            assert_eq!(guide.matches("\n## ").count(), 1);
            for action in actions.split(',') {
                assert!(guide.contains(action), "{name} missing {action}");
            }
        }
    }
    #[test]
    fn every_general_capability_has_a_discovery_route() {
        let skills = super::bundled_skills();
        for name in crate::ai::tools::definitions::names() {
            if name == "agenda_apply_change"
                || crate::ai::tools::skill_tools::INITIAL.contains(&name)
            {
                continue;
            }
            assert!(
                skills.iter().any(|s| s.tools.iter().any(|t| t == name)),
                "undiscoverable tool: {name}"
            );
        }
    }
}
