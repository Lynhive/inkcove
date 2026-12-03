//! 周期活动统计、AI 日程报告生成以及显式授权的日程文档关联工具。
use super::{
    host::{resolve_workspace_path, ResolveOptions, ToolHost},
    ToolArgs, ToolExecutor, ToolOutcome,
};
use crate::agenda::{
    documents::{AgendaDocumentService, AncestorOptions},
    reports::{self, AuthoredReport, ReportPeriod, ReportRange},
    time, AgendaStore,
};
use crate::ai::permission::AiToolAction;
use chrono::NaiveDate;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const GUIDE: &str = "# 日程活动、报告与文档关联\n\
- 用户问今天写了什么文档时，先 activity_range 获取完整日期范围；仅新建和保存算写作，打开不算。保留重复保存次数但按路径去重列文档，不用首页topNotes当完整结果。\n\
- 用户问今天做什么时，先 agenda_overview / agenda_report_context 查实际待办、排期、开始日期与截止。只有用户询问或明确授权规划才提出规划方案，不在查询或总结中主动排程。\n\
- task.start 是逻辑开始、task.due 是逻辑截止，独立于 entry.start/end 的实际排期；排期操作不修改逻辑期限。标准 routine 每周期物化稳定 task 实例，future 实例的系统 created_at/updated_at 不代表用户当期创建或处理。task status=failed 表示未能完成，是终态；pending/planned 尚未处理不等于 failed。\n\
- 需要总结时加载“日程总结与证据”，读取 agenda_report_context，多维总结真实活动、完成、未能完成、未处理、排期与项目/愿景/目标进展。说明当前快照、保留日志和正文摘录的限制。\n\
- 可以根据文档内容与事项目标建议匹配关联，但必须先向用户列出具体文档路径、稳定事项ID与理由，并询问是否挂载。等待授权后加载“日程文档关联”，通过 agenda_document_links attach_batch 一次提交；不得因为查询、报告生成、相似标题或已开启自动执行而自行挂载。\n\
- 祖先关联（目标/愿景/项目）也要在授权范围内，默认全部false。标题相同并不等于同一事项。set只替换当前事项的手工关联，保留其他后代来源；detach只处理明确目标。\n\
- 生成报告的授权只允许输出报告，不能改事项状态、排期、上层进度或其他文档。agenda_report_create不会覆盖既有报告，有本期报告时先询问打开/取消/新版本，获得重新生成授权后才 allowNewVersion=true。只有工具status=applied且返回实际文件path才报告已保存。";

const TOOLS: &[&str] = &[
    "activity_range",
    "agenda_report_context",
    "agenda_report_create",
    "agenda_document_links",
];
pub struct AgendaDocumentToolExecutor {
    host: Arc<dyn ToolHost>,
    store: Arc<AgendaStore>,
}
impl AgendaDocumentToolExecutor {
    pub fn new(host: Arc<dyn ToolHost>, store: Arc<AgendaStore>) -> Self {
        Self { host, store }
    }
    fn service(&self) -> AgendaDocumentService {
        AgendaDocumentService::new(self.store.workspace())
    }
    fn resolve(&self, raw: &str) -> Result<PathBuf, String> {
        resolve_workspace_path(
            self.host.as_ref(),
            Some(raw),
            ResolveOptions {
                fallback_to_selection: false,
                allow_mochi_dir: false,
            },
        )
        .map(PathBuf::from)
    }
    fn visible(&self, path: &Path) -> bool {
        self.host.is_path_visible(&path.to_string_lossy())
    }
    fn range(&self, args: &ToolArgs) -> Result<ReportRange, String> {
        let period = ReportPeriod::from_wire(args.str_opt("period").unwrap_or("day"))
            .ok_or(mochi_i18n::text("agenda.report.error.period"))?;
        let date = parse_date(args.str_opt("date").unwrap_or("today"))?;
        Ok(ReportRange::for_period(period, date))
    }
}
fn parse_date(raw: &str) -> Result<NaiveDate, String> {
    match raw {
        "today" | "今天" => Ok(time::now().date()),
        _ => time::parse_date(raw).ok_or_else(|| {
            mochi_i18n::message("agenda.report.error.date", &[("date", raw.into())])
        }),
    }
}

impl ToolExecutor for AgendaDocumentToolExecutor {
    fn handles(&self, name: &str) -> bool {
        TOOLS.contains(&name)
    }
    fn required_actions(&self, name: &str, args: &ToolArgs) -> Vec<(AiToolAction, Option<String>)> {
        let mut actions = vec![(AiToolAction::ReadFile, None)];
        if name == "agenda_report_create" {
            let library = self
                .service()
                .library_path()
                .ok()
                .flatten()
                .unwrap_or_else(|| {
                    self.store
                        .workspace()
                        .join(crate::paths::KNOWLEDGE_BASE_TYPE_NAME)
                        .join("日程待办")
                });
            let folder = self
                .range(args)
                .map(|range| range.period.folder())
                .unwrap_or("日报");
            actions.push((
                AiToolAction::WriteFile,
                Some(library.join(folder).to_string_lossy().into_owned()),
            ));
        } else if name == "agenda_document_links" {
            let action = args.str_opt("action").unwrap_or("list");
            if !matches!(action, "list" | "by_document") {
                actions.push((AiToolAction::WriteFile, None));
            }
            for raw in args
                .str_array("paths")
                .into_iter()
                .chain(args.str_opt("path").map(str::to_owned))
            {
                let path = self
                    .resolve(&raw)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned());
                actions.push((AiToolAction::ReadFile, path));
            }
            for selection in args.value()["selections"].as_array().into_iter().flatten() {
                if let Some(raw) = selection["path"].as_str() {
                    actions.push((
                        AiToolAction::ReadFile,
                        self.resolve(raw)
                            .ok()
                            .map(|p| p.to_string_lossy().into_owned()),
                    ));
                }
            }
        }
        actions
    }
    fn call(&self, name: &str, args: &ToolArgs) -> ToolOutcome {
        match name {
            "activity_range" => {
                let start = parse_date(args.str_opt("start").unwrap_or("today"))?;
                let end = parse_date(args.str_opt("end").unwrap_or("today"))?;
                let mut events =
                    reports::activity_range(self.store.workspace(), start, end, time::now())
                        .map_err(|error| error.to_string())?;
                let total = events.len();
                events.retain(|event| {
                    event
                        .relative_path
                        .as_deref()
                        .is_none_or(|path| self.visible(&self.store.workspace().join(path)))
                });
                let documents = reports::written_documents(self.store.workspace(), &events);
                Ok(
                    json!({"start":start,"end":end,"events":events,"writtenDocuments":documents,"recordedEvents":total,"excludedInvisibleEvents":total-events.len(),"completeRecordedRange":true,"limitations":[mochi_i18n::text("agenda.report.tool.activity_limit_1"),mochi_i18n::text("agenda.report.tool.activity_limit_2")]}),
                )
            }
            "agenda_report_context" => {
                let context = reports::collect_context_visible(
                    self.store.workspace(),
                    self.range(args)?,
                    time::now(),
                    |path| self.visible(path),
                )
                .map_err(|error| format!("{error:#}"))?;
                serde_json::to_value(context).map_err(|error| error.to_string())
            }
            "agenda_report_create" => {
                if args.bool_opt("userAuthorized") != Some(true) {
                    return Err(mochi_i18n::text("agenda.report.error.authorization").into());
                }
                let range = self.range(args)?;
                if let Some(path) = reports::existing_report(self.store.workspace(), &range)
                    .map_err(|error| format!("{error:#}"))?
                {
                    if args.bool_opt("allowNewVersion") != Some(true) {
                        return Ok(
                            json!({"status":"needs_decision","existingPath":path,"message":mochi_i18n::text("agenda.report.tool.existing")}),
                        );
                    }
                }
                let report = args
                    .get("report")
                    .ok_or(mochi_i18n::text("agenda.report.error.report_required"))?;
                let authored = AuthoredReport::parse(&report.to_string())
                    .map_err(|error| format!("{error:#}"))?;
                let context = reports::collect_context_visible(
                    self.store.workspace(),
                    range,
                    time::now(),
                    |path| self.visible(path),
                )
                .map_err(|error| format!("{error:#}"))?;
                let path = reports::save_report(self.store.workspace(), &context, &authored)
                    .map_err(|error| format!("{error:#}"))?;
                self.host.notify_change(super::host::FileChange::Write {
                    path: path.to_string_lossy().into_owned(),
                });
                Ok(
                    json!({"status":"applied","applied":true,"path":path,"message":mochi_i18n::text("agenda.report.tool.saved")}),
                )
            }
            "agenda_document_links" => self.links(args),
            _ => Err(mochi_i18n::message(
                "agenda.report.error.unsupported_tool",
                &[("name", name.into())],
            )),
        }
    }
}

impl AgendaDocumentToolExecutor {
    fn links(&self, args: &ToolArgs) -> ToolOutcome {
        let service = self.service();
        let data = self.store.load().map_err(|error| format!("{error:#}"))?;
        let action = args.str_opt("action").unwrap_or("list");
        if !matches!(action, "list" | "by_document")
            && args.bool_opt("userAuthorized") != Some(true)
        {
            return Err(mochi_i18n::text("agenda.report.error.link_authorization").into());
        }
        match action {
            "list" => {
                let id = args.str_required("itemId")?;
                let mounts = service
                    .docs_for_item(&data, id)
                    .map_err(|error| format!("{error:#}"))?
                    .into_iter()
                    .filter(|mount| {
                        self.visible(&self.store.workspace().join(&mount.document_path))
                    })
                    .collect::<Vec<_>>();
                Ok(json!({"itemId":id,"documents":mounts}))
            }
            "by_document" => {
                let path = self.resolve(args.str_required("path")?)?;
                if !self.visible(&path) {
                    return Err(mochi_i18n::text("agenda.report.error.invisible").into());
                }
                Ok(
                    json!({"items":service.items_for_document(&data,&path).map_err(|error|format!("{error:#}"))?}),
                )
            }
            "attach_batch" => {
                let selections = args.value()["selections"]
                    .as_array()
                    .ok_or(mochi_i18n::text("agenda.report.error.selections_array"))?;
                if selections.is_empty() || selections.len() > 200 {
                    return Err(mochi_i18n::text("agenda.report.error.selections_count").into());
                }
                let mut batch = vec![];
                for selection in selections {
                    let raw = selection["path"]
                        .as_str()
                        .ok_or(mochi_i18n::text("agenda.report.error.selection_path"))?;
                    let path = self.resolve(raw)?;
                    if !self.visible(&path) {
                        return Err(mochi_i18n::text("agenda.report.error.invisible").into());
                    }
                    let ids: Vec<String> = selection["itemIds"]
                        .as_array()
                        .ok_or(mochi_i18n::text("agenda.report.error.item_ids"))?
                        .iter()
                        .map(|id| {
                            id.as_str()
                                .map(str::to_owned)
                                .ok_or(mochi_i18n::text("agenda.report.error.item_id_type"))
                        })
                        .collect::<Result<_, _>>()?;
                    if ids.is_empty() || ids.len() > 200 {
                        return Err(mochi_i18n::text("agenda.report.error.item_ids_count").into());
                    }
                    batch.push((
                        path,
                        ids,
                        AncestorOptions {
                            goals: selection["includeGoals"].as_bool().unwrap_or(false),
                            wishes: selection["includeWishes"].as_bool().unwrap_or(false),
                            projects: selection["includeProjects"].as_bool().unwrap_or(false),
                        },
                    ));
                }
                service
                    .attach_batch(&data, &batch)
                    .map_err(|error| format!("{error:#}"))?;
                Ok(
                    json!({"status":"applied","applied":true,"documentCount":batch.len(),"message":mochi_i18n::text("agenda.report.tool.attached")}),
                )
            }
            "set" => {
                let id = args.str_required("itemId")?;
                if !args.get("paths").is_some_and(|paths| paths.is_array()) {
                    return Err(mochi_i18n::text("agenda.report.error.set_paths").into());
                }
                let paths = args
                    .str_array("paths")
                    .iter()
                    .map(|path| self.resolve(path))
                    .collect::<Result<Vec<_>, _>>()?;
                if paths.iter().any(|path| !self.visible(path)) {
                    return Err(mochi_i18n::text("agenda.report.error.invisible").into());
                }
                service
                    .set_manual_documents(&data, id, &paths)
                    .map_err(|error| format!("{error:#}"))?;
                Ok(
                    json!({"status":"applied","applied":true,"itemId":id,"documents":service.docs_for_item(&data,id).map_err(|error|format!("{error:#}"))?}),
                )
            }
            "detach" => {
                let id = args.str_required("itemId")?;
                let path = self.resolve(args.str_required("path")?)?;
                if !self.visible(&path) {
                    return Err(mochi_i18n::text("agenda.report.error.invisible").into());
                }
                service
                    .detach(&data, id, &path)
                    .map_err(|error| format!("{error:#}"))?;
                Ok(json!({"status":"applied","applied":true,"itemId":id}))
            }
            _ => Err(mochi_i18n::text("agenda.report.error.link_action").into()),
        }
    }
}
